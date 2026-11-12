use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::accounts::RunAs;
use crate::boards::BoardConfig;
use crate::model::Autonomy;
use crate::paths::expand_home;

pub const LIGHT_MODEL: &str = "claude-haiku-5-5";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub max_workers: usize,
    pub refresh_minutes: u64,
    pub work_hours: WorkHours,
    pub autonomy: Autonomy,
    #[serde(alias = "tmux_session")]
    pub session_prefix: String,
    pub open_in: OpenIn,
    pub open_command: Vec<String>,
    pub claude_command: String,
    pub worker_model: Option<String>,
    pub worker_chrome: bool,
    pub resume_after_restart: ResumeAfterRestart,
    pub terminal: TerminalConfig,
    pub scratch_dir: String,
    pub repos: BTreeMap<String, RepoConfig>,
    pub outward: OutwardRules,
    pub collector: CollectorConfig,
    pub gmail: GmailConfig,
    pub atlassian: AtlassianConfig,
    pub slack: SlackConfig,
    pub accounts: AccountsConfig,
    pub web: WebConfig,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub boards: BTreeMap<String, BoardConfig>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResumeAfterRestart {
    #[default]
    Ask,
    Auto,
    Off,
}

impl ResumeAfterRestart {
    pub fn as_str(self) -> &'static str {
        match self {
            ResumeAfterRestart::Ask => "ask",
            ResumeAfterRestart::Auto => "auto",
            ResumeAfterRestart::Off => "off",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "truecolor")]
    TrueColor,
    #[serde(rename = "256")]
    Palette256,
}

impl ColorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ColorMode::Auto => "auto",
            ColorMode::TrueColor => "truecolor",
            ColorMode::Palette256 => "256",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SymbolMode {
    #[default]
    Auto,
    Rich,
    Plain,
}

impl SymbolMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SymbolMode::Auto => "auto",
            SymbolMode::Rich => "rich",
            SymbolMode::Plain => "plain",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TerminalConfig {
    pub colors: ColorMode,
    pub symbols: SymbolMode,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpenIn {
    #[default]
    Board,
    NewWindow,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SlackMode {
    #[default]
    Connector,
    Token,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SlackConfig {
    pub mode: SlackMode,
    pub lookback_hours: u32,
    pub max_messages: usize,
    pub queries: Vec<String>,
}

impl Default for SlackConfig {
    fn default() -> Self {
        Self {
            mode: SlackMode::Connector,
            lookback_hours: 48,
            max_messages: 40,
            queries: vec!["<@{me}>".to_string(), "to:me".to_string()],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AccountsConfig {
    pub enabled: bool,
    pub auto_switch: bool,
    pub switch_at: u32,
    pub switch_strategy: crate::accounts::Strategy,
    pub poll_minutes: u64,
    pub cswap_command: Option<String>,
    pub names: BTreeMap<String, String>,
    #[serde(skip)]
    pub run_as: Option<RunAs>,
}

impl Default for AccountsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_switch: true,
            switch_at: 95,
            switch_strategy: crate::accounts::Strategy::Best,
            poll_minutes: 5,
            cswap_command: None,
            names: BTreeMap::new(),
            run_as: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AtlassianConfig {
    pub connector: String,
}

impl Default for AtlassianConfig {
    fn default() -> Self {
        Self {
            connector: "Atlassian".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GmailConfig {
    pub account: String,
    pub imap_host: String,
    pub client_file: String,
    pub query: String,
    pub max_threads: u32,
}

impl Default for GmailConfig {
    fn default() -> Self {
        Self {
            account: String::new(),
            imap_host: "imap.gmail.com".to_string(),
            client_file: "~/.config/pushpak/google-client.json".to_string(),
            query: "in:inbox (is:unread OR is:starred) newer_than:3d -category:promotions -category:social -category:updates -category:forums".to_string(),
            max_threads: 30,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkHours {
    pub start_hour: u32,
    pub end_hour: u32,
    pub weekdays_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RepoConfig {
    pub path: String,
    pub base: String,
    pub worktrees: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OutwardRules {
    pub tools: Vec<String>,
    pub commands: Vec<String>,
    pub autopilot_asks: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CollectorConfig {
    pub model: Option<String>,
    pub light_model: Option<String>,
    pub timeout_secs: u64,
    pub sources: Vec<String>,
    pub about_me: String,
    pub skill_hints: String,
    pub extra_instructions: String,
    pub allowed_tools: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_workers: 5,
            refresh_minutes: 30,
            work_hours: WorkHours::default(),
            autonomy: Autonomy::Ask,
            session_prefix: "pushpak".to_string(),
            open_in: OpenIn::Board,
            open_command: [
                "open",
                "-na",
                "Ghostty",
                "--args",
                "-e",
                "tmux",
                "attach-session",
                "-t",
                "={session}",
            ]
            .map(String::from)
            .to_vec(),
            claude_command: "claude".to_string(),
            worker_model: None,
            worker_chrome: true,
            resume_after_restart: ResumeAfterRestart::Ask,
            terminal: TerminalConfig::default(),
            scratch_dir: "~/.local/state/pushpak/scratch".to_string(),
            repos: BTreeMap::new(),
            outward: OutwardRules::default(),
            collector: CollectorConfig::default(),
            gmail: GmailConfig::default(),
            atlassian: AtlassianConfig::default(),
            slack: SlackConfig::default(),
            accounts: AccountsConfig::default(),
            web: WebConfig::default(),
            boards: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WebConfig {
    pub enabled: bool,
    pub port: u16,
    pub host: String,
    pub allowed_login: String,
    pub push: bool,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 7878,
            host: String::new(),
            allowed_login: String::new(),
            push: true,
        }
    }
}

impl Default for WorkHours {
    fn default() -> Self {
        Self {
            start_hour: 9,
            end_hour: 19,
            weekdays_only: true,
        }
    }
}

impl Default for OutwardRules {
    fn default() -> Self {
        let tools = [
            "mcp__claude_ai_Slack__slack_send_message*",
            "mcp__claude_ai_Slack__slack_schedule_message",
            "mcp__claude_ai_Slack__slack_add_reaction",
            "mcp__claude_ai_Slack__slack_create_*",
            "mcp__claude_ai_Slack__slack_update_*",
            "mcp__claude_ai_Slack__slack_add_list_record",
            "mcp__claude_ai_Atlassian__create*",
            "mcp__claude_ai_Atlassian__edit*",
            "mcp__claude_ai_Atlassian__update*",
            "mcp__claude_ai_Atlassian__transition*",
            "mcp__claude_ai_Atlassian__add*",
            "*mail*send*",
            "*Mail*send*",
            "mcp__claude_ai_Gmail__trash_*",
            "mcp__claude_ai_Gmail__mark_*_spam",
        ];
        let commands = [
            "gh pr merge",
            "gh pr comment",
            "gh pr review",
            "gh pr create",
            "gh pr ready",
            "gh pr close",
            "gh pr edit",
            "gh issue comment",
            "gh issue create",
            "gh issue close",
            "gh issue edit",
            "gh api -X POST",
            "gh api -X PATCH",
            "gh api -X PUT",
            "gh api -X DELETE",
            "gh api --method POST",
            "gh api --method PATCH",
            "gh api --method PUT",
            "gh api --method DELETE",
            "git push",
        ];
        Self {
            tools: tools.iter().map(|s| s.to_string()).collect(),
            commands: commands.iter().map(|s| s.to_string()).collect(),
            autopilot_asks: vec![
                "mcp__claude_ai_Slack__slack_send_message".to_string(),
                "mcp__claude_ai_Slack__slack_schedule_message".to_string(),
            ],
        }
    }
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            model: None,
            light_model: Some(LIGHT_MODEL.to_string()),
            timeout_secs: 600,
            sources: vec![
                "github".into(),
                "jira".into(),
                "slack".into(),
                "gmail".into(),
            ],
            about_me: String::new(),
            skill_hints: String::new(),
            extra_instructions: String::new(),
            allowed_tools: vec![
                "Bash(gh pr list:*)".into(),
                "Bash(gh pr view:*)".into(),
                "Bash(gh pr checks:*)".into(),
                "Bash(gh search:*)".into(),
                "Bash(gh issue list:*)".into(),
                "Bash(gh issue view:*)".into(),
                "mcp__claude_ai_Slack__slack_search_public_and_private".into(),
                "mcp__claude_ai_Slack__slack_search_public".into(),
                "mcp__claude_ai_Slack__slack_read_channel".into(),
                "mcp__claude_ai_Slack__slack_read_thread".into(),
                "mcp__claude_ai_Slack__slack_read_user_profile".into(),
                "mcp__claude_ai_Atlassian__searchJiraIssuesUsingJql".into(),
                "mcp__claude_ai_Atlassian__getJiraIssue".into(),
                "mcp__claude_ai_Atlassian__atlassianUserInfo".into(),
                "mcp__claude_ai_Atlassian__getAccessibleAtlassianResources".into(),
                "mcp__claude_ai_Gmail__search_threads".into(),
                "mcp__claude_ai_Gmail__get_thread".into(),
                "mcp__claude_ai_Gmail__get_message".into(),
            ],
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&raw).with_context(|| format!("parse {}", path.display()))
    }

    pub fn parse(raw: &str) -> Result<Self> {
        Ok(toml::from_str(raw)?)
    }

    pub fn write_default(path: &Path) -> Result<bool> {
        if path.exists() {
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string_pretty(&Self::default())?)?;
        Ok(true)
    }

    pub fn scratch_path(&self) -> PathBuf {
        expand_home(&self.scratch_dir)
    }

    pub fn repo(&self, slug: &str) -> Option<ResolvedRepo> {
        self.repos.get(slug).map(|r| ResolvedRepo {
            path: expand_home(&r.path),
            base: r.base.clone(),
            worktrees: expand_home(&r.worktrees),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedRepo {
    pub path: PathBuf,
    pub base: String,
    pub worktrees: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_open_in_the_board_window_unless_the_config_says_new_window() {
        assert_eq!(Config::default().open_in, OpenIn::Board);
        let cfg: Config = toml::from_str("open_in = \"new_window\"").unwrap();
        assert_eq!(cfg.open_in, OpenIn::NewWindow);
    }

    #[test]
    fn empty_file_gives_defaults() {
        let cfg = Config::parse("").unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.max_workers, 5);
    }

    #[test]
    fn partial_file_overrides_only_given_keys() {
        let cfg = Config::parse(
            "max_workers = 3\nautonomy = \"autonomous\"\n[repos.\"me/x\"]\npath = \"/tmp/x\"\nbase = \"main\"\nworktrees = \"/tmp/x.wt\"\n",
        )
        .unwrap();
        assert_eq!(cfg.max_workers, 3);
        assert_eq!(cfg.autonomy, Autonomy::Autonomous);
        assert_eq!(cfg.refresh_minutes, 30);
        let repo = cfg.repo("me/x").unwrap();
        assert_eq!(repo.base, "main");
        assert_eq!(repo.path, PathBuf::from("/tmp/x"));
        assert!(cfg.repo("acme/webapp").is_none());
    }

    #[test]
    fn default_round_trips_through_toml() {
        let text = toml::to_string_pretty(&Config::default()).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), Config::default());
    }
}
