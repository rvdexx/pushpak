use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};

use crate::config::OutwardRules;
use crate::gate::is_outward;
use crate::outbox::deliver;
use crate::protocol::{GateVerdict, Request, Response, WorkerState};

const NOTICE_TIMEOUT: Duration = Duration::from_secs(3);

pub fn socket_from_env(default: &Path) -> PathBuf {
    std::env::var_os("PUSHPAK_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| default.to_path_buf())
}

pub fn run_hook(event: &str, socket: &Path, outbox: &Path, rules: &OutwardRules) -> Result<()> {
    let Ok(card_id) = std::env::var("PUSHPAK_CARD_ID") else {
        return Ok(());
    };
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let payload: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let output = hook_output(
        event,
        &card_id,
        payload,
        |request, timeout| deliver(socket, outbox, request, timeout),
        |tool_name, tool_input| is_outward(rules, tool_name, tool_input),
    );
    if let Some(output) = output {
        println!("{output}");
    }
    Ok(())
}

pub fn hook_output(
    event: &str,
    card_id: &str,
    payload: Value,
    transport: impl Fn(&Request, Option<Duration>) -> Result<Response>,
    outward_while_offline: impl Fn(&str, &Value) -> bool,
) -> Option<Value> {
    if event != "PreToolUse" {
        let _ = transport(
            &Request::Hook {
                card_id: card_id.into(),
                event: event.into(),
                payload,
            },
            Some(NOTICE_TIMEOUT),
        );
        return None;
    }
    let tool_name = payload
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let tool_input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let request = Request::Gate {
        card_id: card_id.into(),
        tool_name: tool_name.clone(),
        tool_input: tool_input.clone(),
    };
    let (decision, reason, updated_input) = match transport(&request, None) {
        Ok(Response::Gate {
            verdict: GateVerdict::Pass,
            ..
        }) => return None,
        Ok(Response::Gate {
            verdict: GateVerdict::Allow,
            reason,
            updated_input,
        }) => ("allow", reason, updated_input),
        Ok(Response::Gate {
            verdict: GateVerdict::Deny,
            reason,
            ..
        }) => ("deny", reason, None),
        Ok(other) => (
            "ask",
            format!("pushpak gave an unexpected reply: {other:?}"),
            None,
        ),
        Err(_) if !outward_while_offline(&tool_name, &tool_input) => return None,
        Err(err) => (
            "ask",
            format!(
                "pushpak is not reachable ({err}); approve this outward action here in the terminal"
            ),
            None,
        ),
    };
    let mut output = json!({
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
        "permissionDecisionReason": reason
    });
    if let Some(input) = updated_input {
        output["updatedInput"] = input;
    }
    Some(json!({ "hookSpecificOutput": output }))
}

pub fn run_mcp(card_id: &str, socket: &Path, outbox: &Path) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = mcp_reply(&message, card_id, |request| {
            deliver(socket, outbox, request, Some(NOTICE_TIMEOUT))
        }) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

pub fn mcp_reply(
    message: &Value,
    card_id: &str,
    transport: impl Fn(&Request) -> Result<Response>,
) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let result = match method {
        "initialize" => {
            let version = message
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "pushpak", "version": env!("CARGO_PKG_VERSION") }
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_definitions() }),
        "tools/call" => call_tool(
            message.get("params").unwrap_or(&Value::Null),
            card_id,
            transport,
        ),
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("unknown method {method}") }
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "report_status",
            "description": "Tell the user's pushpak board what this worker is doing. state=working with a short step name when a major step starts; state=blocked with a note when the user must decide or answer; state=done with a summary when the task is finished.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "state": { "type": "string", "enum": ["working", "blocked", "done"] },
                    "step": { "type": "string", "description": "Short step name, a few words." },
                    "note": { "type": "string", "description": "Detail for the user: the question when blocked, the summary when done." }
                },
                "required": ["state"]
            }
        },
        {
            "name": "report_link",
            "description": "Attach a link to this card on the user's pushpak board: a PR, ticket, Slack message, document or anything else you created or acted on.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "description": "pr, ticket, slack, doc or other" },
                    "url": { "type": "string" }
                },
                "required": ["kind", "url"]
            }
        }
    ])
}

fn call_tool(
    params: &Value,
    card_id: &str,
    transport: impl Fn(&Request) -> Result<Response>,
) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let args = params.get("arguments").cloned().unwrap_or(Value::Null);
    let text_arg = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string);
    let request = match name {
        "report_status" => match text_arg("state").as_deref().and_then(WorkerState::parse) {
            Some(state) => Request::Status {
                card_id: card_id.into(),
                state,
                step: text_arg("step"),
                note: text_arg("note"),
            },
            None => return tool_error("state must be working, blocked or done"),
        },
        "report_link" => match (text_arg("kind"), text_arg("url")) {
            (Some(kind), Some(url)) => Request::Link {
                card_id: card_id.into(),
                kind,
                url,
            },
            _ => return tool_error("kind and url are required"),
        },
        _ => return tool_error(&format!("unknown tool {name}")),
    };
    match transport(&request) {
        Ok(Response::Ok) => {
            json!({ "content": [{ "type": "text", "text": "Reported to pushpak." }] })
        }
        Ok(other) => tool_error(&format!("pushpak replied {other:?}")),
        Err(err) => tool_error(&format!(
            "pushpak is not reachable: {err}. Carry on with the task."
        )),
    }
}

fn tool_error(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn non_gate_hooks_are_fire_and_forget() {
        let seen = RefCell::new(None);
        let out = hook_output(
            "Stop",
            "c",
            json!({"x": 1}),
            |req, timeout| {
                seen.replace(Some((req.clone(), timeout)));
                Ok(Response::Ok)
            },
            |_, _| true,
        );
        assert!(out.is_none());
        let (req, timeout) = seen.into_inner().unwrap();
        assert_eq!(
            req,
            Request::Hook {
                card_id: "c".into(),
                event: "Stop".into(),
                payload: json!({"x": 1})
            }
        );
        assert_eq!(timeout, Some(NOTICE_TIMEOUT));
    }

    #[test]
    fn gate_pass_prints_nothing_and_waits_without_timeout() {
        let out = hook_output(
            "PreToolUse",
            "c",
            json!({"tool_name": "Read"}),
            |req, timeout| {
                assert!(matches!(req, Request::Gate { .. }));
                assert_eq!(timeout, None);
                Ok(Response::Gate {
                    verdict: GateVerdict::Pass,
                    reason: String::new(),
                    updated_input: None,
                })
            },
            |_, _| true,
        );
        assert!(out.is_none());
    }

    #[test]
    fn gate_deny_and_unreachable_pushpak_map_to_hook_decisions() {
        let deny = hook_output(
            "PreToolUse",
            "c",
            json!({"tool_name": "Bash"}),
            |_, _| {
                Ok(Response::Gate {
                    verdict: GateVerdict::Deny,
                    reason: "rewrite it".into(),
                    updated_input: None,
                })
            },
            |_, _| true,
        )
        .unwrap();
        assert_eq!(deny["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(
            deny["hookSpecificOutput"]["permissionDecisionReason"],
            "rewrite it"
        );
        let edited = hook_output(
            "PreToolUse",
            "c",
            json!({"tool_name": "Bash"}),
            |_, _| {
                Ok(Response::Gate {
                    verdict: GateVerdict::Allow,
                    reason: "ok".into(),
                    updated_input: Some(json!({"command": "echo hi"})),
                })
            },
            |_, _| true,
        )
        .unwrap();
        assert_eq!(edited["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(
            edited["hookSpecificOutput"]["updatedInput"],
            json!({"command": "echo hi"})
        );
        let down = hook_output(
            "PreToolUse",
            "c",
            json!({}),
            |_, _| anyhow::bail!("refused"),
            |_, _| true,
        )
        .unwrap();
        assert_eq!(down["hookSpecificOutput"]["permissionDecision"], "ask");
    }

    #[test]
    fn closed_board_only_holds_outward_actions() {
        let rules = crate::config::Config::default().outward;
        let offline = |tool: &str, input: Value| {
            hook_output(
                "PreToolUse",
                "c",
                json!({"tool_name": tool, "tool_input": input}),
                |_, _| anyhow::bail!("connect refused"),
                |name, input| is_outward(&rules, name, input),
            )
        };
        assert!(offline("Read", json!({"file_path": "/x"})).is_none());
        assert!(offline("Bash", json!({"command": "cargo test"})).is_none());
        let push = offline("Bash", json!({"command": "git push origin HEAD"})).unwrap();
        assert_eq!(push["hookSpecificOutput"]["permissionDecision"], "ask");
    }

    #[test]
    fn mcp_lists_tools_and_forwards_status() {
        let list = mcp_reply(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            "c",
            |_| Ok(Response::Ok),
        )
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 2);

        let sent = RefCell::new(None);
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "report_status", "arguments": {"state": "working", "step": "tests"}}});
        let reply = mcp_reply(&call, "c", |req| {
            sent.replace(Some(req.clone()));
            Ok(Response::Ok)
        })
        .unwrap();
        assert!(reply["result"].get("isError").is_none());
        assert_eq!(
            sent.into_inner().unwrap(),
            Request::Status {
                card_id: "c".into(),
                state: WorkerState::Working,
                step: Some("tests".into()),
                note: None
            }
        );
    }

    #[test]
    fn mcp_ignores_notifications_and_rejects_bad_state() {
        assert!(
            mcp_reply(
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                "c",
                |_| Ok(Response::Ok)
            )
            .is_none()
        );
        let call = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "report_status", "arguments": {"state": "sleeping"}}});
        let reply = mcp_reply(&call, "c", |_| panic!("must not send")).unwrap();
        assert_eq!(reply["result"]["isError"], true);
    }
}
