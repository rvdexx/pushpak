use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::collector;
use crate::config::{Config, LIGHT_MODEL, SlackMode};
use crate::gmail;
use crate::imap;
use crate::slack;
use crate::store::Store;

const HEALTH_PREFIX: &str = "source:";
const PROBE_TIMEOUT_SECS: u64 = 180;
const CONNECTOR_PREFIX: &str = "mcp__claude_ai_";
const GITHUB_TOOL_PREFIX: &str = "Bash(gh ";
const DETAIL_LIMIT: usize = 120;

pub const ATLASSIAN_CONNECTORS: [(&str, &str); 2] = [
    ("Atlassian", "Atlassian"),
    ("Atlassian_Rovo", "Atlassian Rovo"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    GitHub,
    Atlassian,
    Slack,
    Gmail,
}

pub const SOURCES: [Source; 4] = [
    Source::GitHub,
    Source::Atlassian,
    Source::Slack,
    Source::Gmail,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GmailReader {
    AppPassword,
    GoogleSignIn,
    Connector,
}

impl GmailReader {
    pub fn current(cfg: &Config) -> Self {
        if imap::has_login(&cfg.gmail) {
            GmailReader::AppPassword
        } else if gmail::has_login(&cfg.gmail) {
            GmailReader::GoogleSignIn
        } else {
            GmailReader::Connector
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GmailReader::AppPassword => "App password",
            GmailReader::GoogleSignIn => "Google sign-in",
            GmailReader::Connector => "claude.ai connector",
        }
    }
}

impl Source {
    pub fn key(self) -> &'static str {
        match self {
            Source::GitHub => "github",
            Source::Atlassian => "jira",
            Source::Slack => "slack",
            Source::Gmail => "gmail",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Source::GitHub => "GitHub",
            Source::Atlassian => "Atlassian",
            Source::Slack => "Slack",
            Source::Gmail => "Gmail",
        }
    }

    pub fn gives(self) -> &'static str {
        match self {
            Source::GitHub => {
                "PRs to review, your PRs with red CI or new comments, assigned issues"
            }
            Source::Atlassian => "Jira issues assigned to you or waiting on you",
            Source::Slack => "mentions, DMs and threads where people wait on you",
            Source::Gmail => "unread and starred mail that needs an answer",
        }
    }

    pub fn enabled(self, cfg: &Config) -> bool {
        cfg.collector.sources.iter().any(|s| s == self.key())
    }

    pub fn reader(self, cfg: &Config, gmail_reader: GmailReader) -> String {
        match self {
            Source::GitHub => "gh CLI".into(),
            Source::Atlassian => format!("{} connector", atlassian_label(&cfg.atlassian.connector)),
            Source::Slack => match cfg.slack.mode {
                SlackMode::Connector => "claude.ai connector".into(),
                SlackMode::Token => "Slack token".into(),
            },
            Source::Gmail => gmail_reader.label().into(),
        }
    }

    pub fn owning(tool: &str) -> Option<Source> {
        if tool.starts_with(GITHUB_TOOL_PREFIX) {
            return Some(Source::GitHub);
        }
        let server = tool.strip_prefix(CONNECTOR_PREFIX)?.split("__").next()?;
        match connector_family(server) {
            "Atlassian" => Some(Source::Atlassian),
            "Slack" => Some(Source::Slack),
            "Gmail" => Some(Source::Gmail),
            _ => None,
        }
    }

    pub fn named_in(text: &str) -> Option<Source> {
        let lower = text.to_lowercase();
        let words: &[(Source, &[&str])] = &[
            (Source::Gmail, &["gmail", "mail"]),
            (Source::Slack, &["slack"]),
            (
                Source::Atlassian,
                &["jira", "atlassian", "rovo", "confluence"],
            ),
            (Source::GitHub, &["github", "gh ", "pull request"]),
        ];
        words
            .iter()
            .find(|(_, names)| names.iter().any(|name| lower.contains(name)))
            .map(|(source, _)| *source)
    }

    fn health_key(self) -> String {
        format!("{HEALTH_PREFIX}{}", self.key())
    }
}

pub fn connector_family(server: &str) -> &str {
    server.split('_').next().unwrap_or(server)
}

pub fn atlassian_label(connector: &str) -> &str {
    ATLASSIAN_CONNECTORS
        .iter()
        .find(|(id, _)| *id == connector)
        .map_or(connector, |(_, label)| label)
}

pub fn atlassian_tool(cfg: &Config, tool: &str) -> String {
    let default_prefix = format!("{CONNECTOR_PREFIX}Atlassian__");
    match tool.strip_prefix(&default_prefix) {
        Some(rest) => format!("{CONNECTOR_PREFIX}{}__{rest}", cfg.atlassian.connector),
        None => tool.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Health {
    pub ok: bool,
    pub detail: String,
    pub at: DateTime<Local>,
}

impl Health {
    pub fn new(ok: bool, detail: impl Into<String>) -> Self {
        let detail: String = detail.into();
        Self {
            ok,
            detail: detail.chars().take(DETAIL_LIMIT).collect(),
            at: Local::now(),
        }
    }
}

pub fn load_health(store: &Store, source: Source) -> Option<Health> {
    let raw = store.setting(&source.health_key()).ok()??;
    serde_json::from_str(&raw).ok()
}

pub fn save_health(store: &Store, source: Source, health: &Health) -> Result<()> {
    store.set_setting(&source.health_key(), &serde_json::to_string(health)?)
}

pub fn clear_health(store: &Store, source: Source) -> Result<()> {
    store.set_setting(&source.health_key(), "")
}

pub fn check(cfg: &Config, source: Source, cwd: &Path) -> Health {
    let result = match source {
        Source::GitHub => check_github(),
        Source::Gmail => check_gmail(cfg, cwd),
        Source::Atlassian => probe(
            cfg,
            cwd,
            &atlassian_tool(cfg, "mcp__claude_ai_Atlassian__atlassianUserInfo"),
        ),
        Source::Slack if cfg.slack.mode == SlackMode::Token => check_slack_token(cfg),
        Source::Slack => probe(cfg, cwd, "mcp__claude_ai_Slack__slack_read_user_profile"),
    };
    match result {
        Ok(health) => health,
        Err(err) => Health::new(false, format!("{err:#}")),
    }
}

fn check_slack_token(cfg: &Config) -> Result<Health> {
    let (me, messages) = slack::recent_messages(&cfg.slack)?;
    Ok(Health::new(
        true,
        format!(
            "{} on {} · {} messages in {} h",
            me.user,
            me.team,
            messages.len(),
            cfg.slack.lookback_hours
        ),
    ))
}

fn check_github() -> Result<Health> {
    let output = Command::new("gh")
        .args(["auth", "status", "--active", "--hostname", "github.com"])
        .output()
        .context("gh is not installed")?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() {
        bail!("gh is not signed in. Run gh auth login in a terminal.");
    }
    Ok(Health::new(
        true,
        match github_account(&text) {
            Some(login) => format!("signed in as {login}"),
            None => "signed in".to_string(),
        },
    ))
}

pub fn github_account(status: &str) -> Option<String> {
    let after = status.split(" account ").nth(1)?;
    let login = after.split_whitespace().next()?;
    Some(
        login
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
            .to_string(),
    )
}

fn check_gmail(cfg: &Config, cwd: &Path) -> Result<Health> {
    let threads = match GmailReader::current(cfg) {
        GmailReader::AppPassword => imap::recent_threads(&cfg.gmail)?,
        GmailReader::GoogleSignIn => gmail::recent_threads(&cfg.gmail)?,
        GmailReader::Connector => {
            return probe(cfg, cwd, "mcp__claude_ai_Gmail__search_threads");
        }
    };
    Ok(Health::new(
        true,
        format!("{} matching threads right now", threads.len()),
    ))
}

pub fn probe_args(cfg: &Config, tool: &str) -> Vec<String> {
    let schema = json!({
        "type": "object",
        "properties": {
            "ok": { "type": "boolean" },
            "detail": { "type": "string" }
        },
        "required": ["ok", "detail"]
    });
    let model = cfg
        .collector
        .light_model
        .clone()
        .unwrap_or_else(|| LIGHT_MODEL.to_string());
    vec![
        "-p".into(),
        "--output-format".into(),
        "json".into(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--model".into(),
        model,
        "--json-schema".into(),
        schema.to_string(),
        "--allowedTools".into(),
        tool.to_string(),
        "--".into(),
        format!(
            "Check that one tool works. Call {tool} once, with the simplest arguments it accepts (for a search, look for anything from the last day). \
Then answer. If it returned data, set ok to true and detail to a short phrase under 60 characters that names the account, user or site it shows. \
If the tool is missing, not connected, needs sign-in, or fails, set ok to false and detail to the reason in under 80 characters. Do nothing else."
        ),
    ]
}

fn probe(cfg: &Config, cwd: &Path, tool: &str) -> Result<Health> {
    let text = collector::run_claude(cfg, &probe_args(cfg, tool), cwd, PROBE_TIMEOUT_SECS)?;
    let (_, answer) = collector::structured_output(&text)?;
    let ok = answer.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    let detail = answer
        .get("detail")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    Ok(Health::new(ok, detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_belong_to_their_source() {
        assert_eq!(Source::owning("Bash(gh pr list:*)"), Some(Source::GitHub));
        assert_eq!(
            Source::owning("mcp__claude_ai_Atlassian_Rovo__getJiraIssue"),
            Some(Source::Atlassian)
        );
        assert_eq!(
            Source::owning("mcp__claude_ai_Atlassian__getJiraIssue"),
            Some(Source::Atlassian)
        );
        assert_eq!(
            Source::owning("mcp__claude_ai_Slack__slack_read_thread"),
            Some(Source::Slack)
        );
        assert_eq!(
            Source::owning("mcp__claude_ai_Gmail__get_thread"),
            Some(Source::Gmail)
        );
        assert_eq!(Source::owning("mcp__pushpak__report_status"), None);
        assert_eq!(Source::owning("Bash(git status:*)"), None);
    }

    #[test]
    fn atlassian_tools_follow_the_chosen_connector() {
        let mut cfg = Config::default();
        let tool = "mcp__claude_ai_Atlassian__getJiraIssue";
        assert_eq!(atlassian_tool(&cfg, tool), tool);
        cfg.atlassian.connector = "Atlassian_Rovo".into();
        assert_eq!(
            atlassian_tool(&cfg, tool),
            "mcp__claude_ai_Atlassian_Rovo__getJiraIssue"
        );
        assert_eq!(
            atlassian_tool(&cfg, "mcp__claude_ai_Slack__x"),
            "mcp__claude_ai_Slack__x"
        );
    }

    #[test]
    fn refresh_errors_name_their_source() {
        assert_eq!(
            Source::named_in("Gmail sign-in read failed (timeout)"),
            Some(Source::Gmail)
        );
        assert_eq!(
            Source::named_in("Could not read: jira: connector not connected"),
            Some(Source::Atlassian)
        );
        assert_eq!(
            Source::named_in("Could not read: Slack search refused"),
            Some(Source::Slack)
        );
        assert_eq!(
            Source::named_in("Could not read: GitHub rate limit"),
            Some(Source::GitHub)
        );
        assert_eq!(Source::named_in("something else"), None);
    }

    #[test]
    fn the_github_login_comes_from_gh_auth_status() {
        let status = "github.com\n  ✓ Logged in to github.com account octocat (keyring)\n  - Active account: true";
        assert_eq!(github_account(status).as_deref(), Some("octocat"));
        assert_eq!(github_account("nothing"), None);
    }

    #[test]
    fn a_probe_runs_one_read_tool_on_the_light_model() {
        let args = probe_args(
            &Config::default(),
            "mcp__claude_ai_Slack__slack_read_user_profile",
        );
        let tools_at = args.iter().position(|a| a == "--allowedTools").unwrap();
        assert_eq!(
            args[tools_at + 1],
            "mcp__claude_ai_Slack__slack_read_user_profile"
        );
        assert_eq!(args[tools_at + 2], "--");
        let model_at = args.iter().position(|a| a == "--model").unwrap();
        assert_eq!(args[model_at + 1], LIGHT_MODEL);
    }

    #[test]
    fn health_survives_a_round_trip_through_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).unwrap();
        assert_eq!(load_health(&store, Source::Slack), None);
        let health = Health::new(false, "not connected");
        save_health(&store, Source::Slack, &health).unwrap();
        assert_eq!(load_health(&store, Source::Slack), Some(health));
        assert_eq!(load_health(&store, Source::Gmail), None);
    }
}
