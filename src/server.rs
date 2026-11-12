use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread;

use anyhow::{Context, Result};

use crate::protocol::{Request, Response};
use crate::web::{WebCommand, WebReply};

pub enum Incoming {
    Notice(Request),
    Gate {
        request: Request,
        reply: Sender<Response>,
    },
    Web {
        command: WebCommand,
        reply: Sender<WebReply>,
    },
}

pub fn start(socket: &Path, events: Sender<Incoming>) -> Result<()> {
    if socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            anyhow::bail!("another pushpak is already running on {}", socket.display());
        }
        std::fs::remove_file(socket)?;
    }
    let listener =
        UnixListener::bind(socket).with_context(|| format!("bind {}", socket.display()))?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let events = events.clone();
            thread::spawn(move || {
                let _ = serve(stream, events);
            });
        }
    });
    Ok(())
}

fn serve(stream: UnixStream, events: Sender<Incoming>) -> Result<()> {
    let mut line = String::new();
    BufReader::new(stream.try_clone()?).read_line(&mut line)?;
    let response = match serde_json::from_str::<Request>(line.trim()) {
        Err(err) => Response::Error {
            message: format!("bad request: {err}"),
        },
        Ok(request @ Request::Gate { .. }) => {
            let (reply, answer) = mpsc::channel();
            events.send(Incoming::Gate { request, reply })?;
            answer.recv().unwrap_or(Response::Error {
                message: "pushpak stopped".into(),
            })
        }
        Ok(request) => {
            events.send(Incoming::Notice(request))?;
            Response::Ok
        }
    };
    write_line(stream, &response)
}

fn write_line(mut stream: UnixStream, response: &Response) -> Result<()> {
    let mut text = serde_json::to_string(response)?;
    text.push('\n');
    stream.write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{GateVerdict, WorkerState, send};
    use serde_json::json;

    #[test]
    fn notices_are_acknowledged_and_gates_wait_for_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let (tx, rx) = mpsc::channel();
        start(&socket, tx).unwrap();

        let status = Request::Status {
            card_id: "c".into(),
            state: WorkerState::Done,
            step: None,
            note: None,
        };
        assert_eq!(send(&socket, &status, None).unwrap(), Response::Ok);
        match rx.recv().unwrap() {
            Incoming::Notice(got) => assert_eq!(got, status),
            _ => panic!("expected a notice"),
        }

        let gate_socket = socket.clone();
        let asker = thread::spawn(move || {
            let gate = Request::Gate {
                card_id: "c".into(),
                tool_name: "Bash".into(),
                tool_input: json!({}),
            };
            send(&gate_socket, &gate, None).unwrap()
        });
        match rx.recv().unwrap() {
            Incoming::Gate { reply, .. } => reply
                .send(Response::Gate {
                    verdict: GateVerdict::Deny,
                    reason: "no".into(),
                    updated_input: None,
                })
                .unwrap(),
            _ => panic!("expected a gate"),
        }
        assert_eq!(
            asker.join().unwrap(),
            Response::Gate {
                verdict: GateVerdict::Deny,
                reason: "no".into(),
                updated_input: None
            }
        );
    }

    #[test]
    fn refuses_to_start_twice_on_one_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let (tx, _rx) = mpsc::channel();
        start(&socket, tx.clone()).unwrap();
        assert!(start(&socket, tx).is_err());
    }
}
