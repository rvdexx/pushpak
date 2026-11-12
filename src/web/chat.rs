use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;

const SUMMARY_LIMIT: usize = 160;
const TRANSCRIPT_SUFFIX: &str = ".jsonl";
const PROJECTS_DIR: &str = "projects";
const MCP_PREFIX: &str = "mcp__";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    You,
    Worker,
    Tool,
    Notice,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChatMessage {
    pub speaker: Speaker,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

impl ChatMessage {
    fn new(speaker: Speaker, text: impl Into<String>, at: Option<String>) -> Self {
        Self {
            speaker,
            text: text.into(),
            tool: None,
            failed: false,
            at,
        }
    }
}

#[derive(Default)]
pub struct Transcript {
    offset: u64,
    unfinished_line: Vec<u8>,
    messages: Vec<ChatMessage>,
    tool_positions: HashMap<String, usize>,
}

impl Transcript {
    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn catch_up(&mut self, path: &Path) -> std::io::Result<()> {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        if length < self.offset {
            std::mem::take(self);
        }
        if length == self.offset {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut fresh = Vec::with_capacity((length - self.offset) as usize);
        file.take(length - self.offset).read_to_end(&mut fresh)?;
        self.offset += fresh.len() as u64;
        self.unfinished_line.extend_from_slice(&fresh);
        let Some(last_newline) = self.unfinished_line.iter().rposition(|b| *b == b'\n') else {
            return Ok(());
        };
        let rest = self.unfinished_line.split_off(last_newline + 1);
        let complete = std::mem::replace(&mut self.unfinished_line, rest);
        for line in complete.split(|b| *b == b'\n') {
            if let Ok(entry) = serde_json::from_slice::<Value>(line) {
                self.take_entry(&entry);
            }
        }
        Ok(())
    }

    fn take_entry(&mut self, entry: &Value) {
        if entry["isSidechain"].as_bool() == Some(true) {
            return;
        }
        let at = entry["timestamp"].as_str().map(str::to_string);
        let is_meta = entry["isMeta"].as_bool() == Some(true);
        let content = &entry["message"]["content"];
        match entry["type"].as_str() {
            Some("user") => self.take_user(content, is_meta, at),
            Some("assistant") => self.take_assistant(content, at),
            _ => {}
        }
    }

    fn take_user(&mut self, content: &Value, is_meta: bool, at: Option<String>) {
        if let Some(text) = content.as_str() {
            if !is_meta {
                self.push_opt(said_by_user(text, at));
            }
            return;
        }
        for part in content.as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("text") if !is_meta => {
                    let text = part["text"].as_str().unwrap_or_default();
                    self.push_opt(said_by_user(text, at.clone()));
                }
                Some("tool_result") if part["is_error"].as_bool() == Some(true) => {
                    let id = part["tool_use_id"].as_str().unwrap_or_default();
                    if let Some(&position) = self.tool_positions.get(id) {
                        self.messages[position].failed = true;
                    }
                }
                _ => {}
            }
        }
    }

    fn take_assistant(&mut self, content: &Value, at: Option<String>) {
        for part in content.as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("text") => {
                    let text = part["text"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() && text != "(no content)" {
                        self.messages
                            .push(ChatMessage::new(Speaker::Worker, text, at.clone()));
                    }
                }
                Some("tool_use") => {
                    let name = part["name"].as_str().unwrap_or("tool");
                    let mut message = ChatMessage::new(
                        Speaker::Tool,
                        tool_summary(name, &part["input"]),
                        at.clone(),
                    );
                    message.tool = Some(short_tool_name(name));
                    if let Some(id) = part["id"].as_str() {
                        self.tool_positions
                            .insert(id.to_string(), self.messages.len());
                    }
                    self.messages.push(message);
                }
                _ => {}
            }
        }
    }

    fn push_opt(&mut self, message: Option<ChatMessage>) {
        if let Some(message) = message {
            self.messages.push(message);
        }
    }
}

fn said_by_user(raw: &str, at: Option<String>) -> Option<ChatMessage> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let notice = |label: &str| Some(ChatMessage::new(Speaker::Notice, label, at.clone()));
    if text.starts_with("<task-notification>") {
        return notice(
            &tag_text(text, "summary").unwrap_or_else(|| "A background task finished".into()),
        );
    }
    if text.starts_with("Another Claude session sent a message") {
        return notice("A message came in from another session");
    }
    if text.starts_with("This session is being continued") {
        return notice("The earlier conversation was summarized to save space");
    }
    if text.starts_with("[Request interrupted") {
        return notice("Interrupted");
    }
    if text.starts_with("<command-name>") {
        let command = tag_text(text, "command-name").unwrap_or_default();
        return notice(&format!("Ran {command}"));
    }
    if text.starts_with('<') {
        return None;
    }
    Some(ChatMessage::new(Speaker::You, text, at))
}

fn tag_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = start + text[start..].find(&close)?;
    let inner = text[start..end].trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

fn short_tool_name(name: &str) -> String {
    match name.strip_prefix(MCP_PREFIX) {
        Some(rest) => rest.rsplit("__").next().unwrap_or(rest).to_string(),
        None => name.to_string(),
    }
}

fn tool_summary(name: &str, input: &Value) -> String {
    let field = |key: &str| input[key].as_str().map(str::to_string);
    let chosen = match name {
        "Bash" => field("description").or_else(|| field("command")),
        "Read" | "Edit" | "Write" | "MultiEdit" => field("file_path"),
        "NotebookEdit" => field("notebook_path"),
        "Grep" | "Glob" => field("pattern"),
        "WebFetch" => field("url"),
        "WebSearch" | "ToolSearch" => field("query"),
        "Skill" => field("skill").map(|skill| format!("/{skill}")),
        "Agent" | "Task" => field("description"),
        "TodoWrite" => Some("Updated the to-do list".into()),
        _ => None,
    };
    let text = chosen.or_else(|| first_text(input)).unwrap_or_default();
    shorten(text.lines().next().unwrap_or_default().trim())
}

fn first_text(input: &Value) -> Option<String> {
    input.as_object()?.values().find_map(|value| {
        value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
    })
}

fn shorten(text: &str) -> String {
    if text.chars().count() <= SUMMARY_LIMIT {
        return text.to_string();
    }
    let cut: String = text.chars().take(SUMMARY_LIMIT).collect();
    format!("{}…", cut.trim_end())
}

pub fn find_transcript(claude_dirs: &[PathBuf], session_id: &str) -> Option<PathBuf> {
    let file_name = format!("{session_id}{TRANSCRIPT_SUFFIX}");
    claude_dirs.iter().find_map(|dir| {
        std::fs::read_dir(dir.join(PROJECTS_DIR))
            .ok()?
            .flatten()
            .map(|project| project.path().join(&file_name))
            .find(|candidate| candidate.is_file())
    })
}

pub fn default_claude_dirs() -> Vec<PathBuf> {
    let from_env = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let from_home = dirs::home_dir().map(|home| home.join(".claude"));
    let mut found: Vec<PathBuf> = from_env.into_iter().chain(from_home).collect();
    found.dedup();
    found
}

#[derive(Default)]
pub struct Chats {
    transcripts: Mutex<HashMap<PathBuf, Transcript>>,
}

impl Chats {
    pub fn latest(&self, path: &Path, limit: usize) -> std::io::Result<(usize, Vec<ChatMessage>)> {
        let mut transcripts = self.transcripts.lock().unwrap_or_else(|e| e.into_inner());
        let transcript = transcripts.entry(path.to_path_buf()).or_default();
        transcript.catch_up(path)?;
        let all = transcript.messages();
        let from = all.len().saturating_sub(limit);
        Ok((all.len(), all[from..].to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn line(value: Value) -> String {
        format!("{value}\n")
    }

    fn user_text(text: &str) -> String {
        line(
            serde_json::json!({"type": "user", "timestamp": "t1", "message": {"role": "user", "content": text}}),
        )
    }

    fn worker_text(text: &str) -> String {
        line(
            serde_json::json!({"type": "assistant", "timestamp": "t2", "message": {"content": [{"type": "text", "text": text}]}}),
        )
    }

    fn tool_use(id: &str, name: &str, input: Value) -> String {
        line(
            serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}}),
        )
    }

    fn tool_error(id: &str) -> String {
        line(
            serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "is_error": true, "content": "boom"}]}}),
        )
    }

    fn read_all(text: &str) -> Vec<ChatMessage> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(&path, text).unwrap();
        let mut transcript = Transcript::default();
        transcript.catch_up(&path).unwrap();
        transcript.messages().to_vec()
    }

    #[test]
    fn user_and_worker_lines_become_chat_bubbles() {
        let messages =
            read_all(&(user_text("please fix it") + &worker_text("Done. The fix is in.")));
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].speaker, Speaker::You);
        assert_eq!(messages[0].text, "please fix it");
        assert_eq!(messages[0].at.as_deref(), Some("t1"));
        assert_eq!(messages[1].speaker, Speaker::Worker);
        assert_eq!(messages[1].text, "Done. The fix is in.");
    }

    #[test]
    fn tool_calls_get_a_short_summary_and_failures_are_marked() {
        let text = tool_use(
            "a",
            "Bash",
            serde_json::json!({"command": "cargo test", "description": "Run the tests"}),
        ) + &tool_use(
            "b",
            "mcp__pushpak__report_status",
            serde_json::json!({"step": "Testing"}),
        ) + &tool_use("c", "Read", serde_json::json!({"file_path": "/x/y.rs"}))
            + &tool_error("a");
        let messages = read_all(&text);
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].tool.as_deref(), Some("Bash"));
        assert_eq!(messages[0].text, "Run the tests");
        assert!(messages[0].failed);
        assert_eq!(messages[1].tool.as_deref(), Some("report_status"));
        assert_eq!(messages[1].text, "Testing");
        assert_eq!(messages[2].text, "/x/y.rs");
        assert!(!messages[2].failed);
    }

    #[test]
    fn machine_messages_are_notices_or_hidden() {
        let meta = line(
            serde_json::json!({"type": "user", "isMeta": true, "message": {"content": "skill body"}}),
        );
        let side = line(
            serde_json::json!({"type": "assistant", "isSidechain": true, "message": {"content": [{"type": "text", "text": "sub agent"}]}}),
        );
        let text = user_text(
            "<task-notification>\n<summary>Build finished</summary>\n</task-notification>",
        ) + &user_text("<system-reminder>hidden</system-reminder>")
            + &user_text("<command-name>/clear</command-name>")
            + &meta
            + &side;
        let messages = read_all(&text);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].speaker, Speaker::Notice);
        assert_eq!(messages[0].text, "Build finished");
        assert_eq!(messages[1].text, "Ran /clear");
    }

    #[test]
    fn reading_again_only_takes_the_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let first = user_text("one");
        let second = worker_text("two");
        let (second_start, second_end) = second.split_at(10);
        std::fs::write(&path, format!("{first}{second_start}")).unwrap();
        let mut transcript = Transcript::default();
        transcript.catch_up(&path).unwrap();
        assert_eq!(transcript.messages().len(), 1);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(second_end.as_bytes())
            .unwrap();
        transcript.catch_up(&path).unwrap();
        assert_eq!(transcript.messages().len(), 2);
        assert_eq!(transcript.messages()[1].text, "two");
    }

    #[test]
    fn a_session_file_is_found_under_any_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-Users-dex-repo");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("abc.jsonl"), "").unwrap();
        let roots = vec![dir.path().join("missing"), dir.path().to_path_buf()];
        assert_eq!(
            find_transcript(&roots, "abc"),
            Some(project.join("abc.jsonl"))
        );
        assert_eq!(find_transcript(&roots, "nope"), None);
    }

    #[test]
    fn the_latest_messages_are_capped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(&path, user_text("a") + &user_text("b") + &user_text("c")).unwrap();
        let chats = Chats::default();
        let (total, latest) = chats.latest(&path, 2).unwrap();
        assert_eq!(total, 3);
        assert_eq!(
            latest.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
    }
}
