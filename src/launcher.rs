use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::accounts::RunAs;
use crate::config::Config;
use crate::model::{Card, CardKind};
use crate::paths::{Paths, safe_file_name};
use crate::tmux::shell_quote;

pub const HOOK_EVENTS: [&str; 6] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "Notification",
    "Stop",
    "SessionEnd",
];

const GATE_TIMEOUT_SECS: u64 = 86_400;

#[derive(Debug, PartialEq)]
pub struct LaunchPlan {
    pub cwd: PathBuf,
    pub worktree_to_create: Option<WorktreeSpec>,
    pub session_id: String,
    pub resume: bool,
    pub session_name: String,
    pub command: String,
    pub settings_file: PathBuf,
    pub mcp_file: PathBuf,
    pub brief_file: PathBuf,
    pub account: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct WorktreeSpec {
    pub repo: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
}

pub fn slug(card: &Card) -> String {
    let source: String = card
        .title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let collapsed = source
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let short: String = collapsed.chars().take(28).collect();
    let trimmed = short.trim_end_matches('-').to_string();
    if trimmed.is_empty() {
        safe_file_name(&card.id)
    } else {
        trimmed
    }
}

pub fn session_name(prefix: &str, card: &Card) -> String {
    let digest = Sha256::digest(card.id.as_bytes());
    let tag: String = digest.iter().take(2).map(|b| format!("{b:02x}")).collect();
    format!("{prefix}-{}-{tag}", slug(card))
}

pub fn plan(card: &Card, cfg: &Config, paths: &Paths) -> LaunchPlan {
    let name = slug(card);
    let card_dir = paths.card_dir(&card.id);
    let repo = card.repo.as_deref().and_then(|r| cfg.repo(r));
    let resume = card.session_id.is_some();
    let session_id = card
        .session_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let (cwd, worktree_to_create) = match (&repo, card.kind) {
        (Some(repo), CardKind::Code) => {
            let path = card
                .worktree
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| repo.worktrees.join(format!("pushpak-{name}")));
            let spec = (!path.exists()).then(|| WorktreeSpec {
                repo: repo.path.clone(),
                path: path.clone(),
                branch: format!("pushpak/{name}"),
                base: repo.base.clone(),
            });
            (path, spec)
        }
        (Some(repo), _) => (repo.path.clone(), None),
        (None, _) => (cfg.scratch_path(), None),
    };

    let settings_file = card_dir.join("settings.json");
    let mcp_file = card_dir.join("mcp.json");
    let brief_file = card_dir.join("brief.md");
    let model = cfg
        .worker_model
        .as_deref()
        .map(|id| format!(" --model {}", shell_quote(id)))
        .unwrap_or_default();
    let chrome = if cfg.worker_chrome { " --chrome" } else { "" };
    let run_as = launch_account(card, cfg, resume);
    let claude = match &run_as {
        Some(run) => std::iter::once(run.runner.to_string_lossy().into_owned())
            .chain(run.args())
            .map(|part| shell_quote(&part))
            .collect::<Vec<_>>()
            .join(" "),
        None => cfg.claude_command.clone(),
    };
    let base = format!(
        "{claude}{model}{chrome} --settings {} --mcp-config {} --append-system-prompt {}",
        shell_quote(&settings_file.to_string_lossy()),
        shell_quote(&mcp_file.to_string_lossy()),
        shell_quote(&worker_instructions(card, &brief_file)),
    );
    let command = if resume {
        format!("{base} --resume {}", shell_quote(&session_id))
    } else {
        format!(
            "{base} --session-id {} \"$(cat {})\"",
            shell_quote(&session_id),
            shell_quote(&brief_file.to_string_lossy())
        )
    };

    LaunchPlan {
        cwd,
        worktree_to_create,
        session_id,
        resume,
        session_name: session_name(&cfg.session_prefix, card),
        command,
        settings_file,
        mcp_file,
        brief_file,
        account: run_as.map(|run| run.email),
    }
}

pub fn launch_account(card: &Card, cfg: &Config, resume: bool) -> Option<RunAs> {
    let current = cfg.accounts.run_as.as_ref()?;
    if !resume {
        return Some(current.clone());
    }
    card.account.as_ref().map(|email| RunAs {
        runner: current.runner.clone(),
        email: email.clone(),
    })
}

pub fn worker_instructions(card: &Card, brief_file: &Path) -> String {
    format!(
        "You are a pushpak worker for the card \"{}\" (id {}). The user tracks you from the pushpak board, not from this window. \
Use the pushpak MCP tool report_status: call it with state=working and a short step name each time you start a major step; \
with state=blocked and a note when you need the user to decide or answer; with state=done and a one-paragraph summary when the task is complete. \
Use report_link for every PR, ticket, Slack message or document you create or act on. \
Some outward actions (posting, merging, pushing, Jira changes) may pause until the user approves them in pushpak; if one is denied, read the reason and adapt. \
Your task brief is in {}. Each pushpak refresh appends what changed outside (new reviews, CI, someone else merging or closing it) to the end of that file. \
Read its end again before every outward action and before reporting done; if the work is already finished or changed, adapt or report blocked.",
        card.title,
        card.id,
        brief_file.display()
    )
}

pub fn settings_json(exe: &Path) -> serde_json::Value {
    let exe = shell_quote(&exe.to_string_lossy());
    let mut hooks = serde_json::Map::new();
    for event in HOOK_EVENTS {
        let mut hook = json!({ "type": "command", "command": format!("{exe} hook {event}") });
        let mut entry = json!({ "hooks": [] });
        if event == "PreToolUse" {
            hook["timeout"] = json!(GATE_TIMEOUT_SECS);
            entry["matcher"] = json!("*");
        }
        entry["hooks"] = json!([hook]);
        hooks.insert(event.to_string(), json!([entry]));
    }
    json!({ "hooks": hooks })
}

pub fn mcp_json(exe: &Path, card_id: &str, socket: &Path, outbox: &Path) -> serde_json::Value {
    json!({
        "mcpServers": {
            "pushpak": {
                "type": "stdio",
                "command": exe.to_string_lossy(),
                "args": ["mcp", "--card", card_id],
                "env": { "PUSHPAK_SOCKET": socket.to_string_lossy(), "PUSHPAK_OUTBOX": outbox.to_string_lossy() }
            }
        }
    })
}

pub fn write_files(
    plan: &LaunchPlan,
    card: &Card,
    exe: &Path,
    socket: &Path,
    outbox: &Path,
) -> Result<()> {
    if let Some(dir) = plan.settings_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        &plan.settings_file,
        serde_json::to_string_pretty(&settings_json(exe))?,
    )?;
    std::fs::write(
        &plan.mcp_file,
        serde_json::to_string_pretty(&mcp_json(exe, &card.id, socket, outbox))?,
    )?;
    std::fs::write(&plan.brief_file, compose_brief(card))?;
    Ok(())
}

pub fn compose_brief(card: &Card) -> String {
    let mut text = card.brief.trim().to_string();
    if text.is_empty() {
        text = format!("Work on: {}", card.title);
    }
    if !card.url.is_empty() && !text.contains(&card.url) {
        text.push_str(&format!("\n\nSource: {}", card.url));
    }
    text
}

pub fn prepare_cwd(plan: &LaunchPlan) -> Result<()> {
    if let Some(spec) = &plan.worktree_to_create {
        create_worktree(spec)?;
    }
    std::fs::create_dir_all(&plan.cwd).with_context(|| format!("create {}", plan.cwd.display()))?;
    Ok(())
}

fn create_worktree(spec: &WorktreeSpec) -> Result<()> {
    let repo = spec.repo.to_string_lossy().to_string();
    let fetch = Command::new("git")
        .args(["-C", &repo, "fetch", "origin", &spec.base])
        .output()?;
    if !fetch.status.success() {
        bail!(
            "git fetch {}: {}",
            spec.base,
            String::from_utf8_lossy(&fetch.stderr).trim()
        );
    }
    if let Some(parent) = spec.path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let path = spec.path.to_string_lossy().to_string();
    let start = format!("origin/{}", spec.base);
    let add = Command::new("git")
        .args([
            "-C",
            &repo,
            "worktree",
            "add",
            &path,
            "-b",
            &spec.branch,
            &start,
        ])
        .output()?;
    if !add.status.success() {
        bail!(
            "git worktree add: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RepoConfig;
    use crate::model::CardState;

    fn card(kind: CardKind, repo: Option<&str>) -> Card {
        Card {
            id: "github:me/x#7".into(),
            source: "github".into(),
            title: "Fix the flaky login test!".into(),
            url: "https://github.com/me/x/pull/7".into(),
            rank: 1,
            reason: String::new(),
            kind,
            repo: repo.map(str::to_string),
            brief: "/pr-ready 7".into(),
            brief_edited: false,
            state: CardState::Inbox,
            autonomy: None,
            worktree: None,
            window: None,
            session_id: None,
            step: None,
            outside_status: String::new(),
            moved_at: None,
            account: None,
            updated_at: String::new(),
            board: String::new(),
        }
    }

    fn cfg_with_repo(root: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.repos.clear();
        cfg.repos.insert(
            "me/x".into(),
            RepoConfig {
                path: root.join("x").to_string_lossy().into(),
                base: "main".into(),
                worktrees: root.join("x.wt").to_string_lossy().into(),
            },
        );
        cfg.scratch_dir = root.join("scratch").to_string_lossy().into();
        cfg
    }

    #[test]
    fn slug_is_short_and_safe() {
        assert_eq!(
            slug(&card(CardKind::Code, None)),
            "fix-the-flaky-login-test"
        );
    }

    #[test]
    fn session_names_differ_for_cards_with_the_same_title() {
        let first = card(CardKind::Code, None);
        let mut second = first.clone();
        second.id = format!("{}-other", first.id);
        let name = session_name("pushpak", &first);
        assert!(name.starts_with("pushpak-fix-the-flaky-login-test-"));
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert_ne!(name, session_name("pushpak", &second));
    }

    #[test]
    fn code_card_with_known_repo_gets_a_new_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let plan = plan(
            &card(CardKind::Code, Some("me/x")),
            &cfg_with_repo(dir.path()),
            &paths,
        );
        let spec = plan.worktree_to_create.unwrap();
        assert_eq!(spec.branch, "pushpak/fix-the-flaky-login-test");
        assert_eq!(spec.base, "main");
        assert_eq!(
            plan.cwd,
            dir.path().join("x.wt/pushpak-fix-the-flaky-login-test")
        );
        assert!(!plan.resume);
        assert!(plan.command.contains("--session-id"));
        assert!(plan.command.contains("\"$(cat "));
    }

    fn with_account(mut cfg: Config, email: &str) -> Config {
        cfg.accounts.run_as = Some(RunAs {
            runner: "/opt/bin/cswap".into(),
            email: email.into(),
        });
        cfg
    }

    #[test]
    fn workers_start_on_the_active_account_through_claude_swap() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let plain = plan(
            &card(CardKind::Admin, None),
            &cfg_with_repo(dir.path()),
            &paths,
        );
        assert!(plain.command.starts_with("claude "));
        assert_eq!(plain.account, None);
        let cfg = with_account(cfg_with_repo(dir.path()), "me@beta.com");
        let started = plan(&card(CardKind::Admin, None), &cfg, &paths);
        assert!(
            started
                .command
                .starts_with("'/opt/bin/cswap' 'run' 'me@beta.com' '--' --chrome --settings "),
            "{}",
            started.command
        );
        assert_eq!(started.account.as_deref(), Some("me@beta.com"));
    }

    #[test]
    fn a_resumed_worker_keeps_the_account_it_started_on() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let cfg = with_account(cfg_with_repo(dir.path()), "me@beta.com");
        let mut started = card(CardKind::Admin, None);
        started.session_id = Some("s1".into());
        started.account = Some("me@alpha.com".into());
        let resumed = plan(&started, &cfg, &paths);
        assert!(resumed.command.contains("'me@alpha.com' '--'"));
        assert!(resumed.command.contains("--resume 's1'"));
        started.account = None;
        let older = plan(&started, &cfg, &paths);
        assert!(older.command.starts_with("claude "));
    }

    #[test]
    fn review_card_runs_in_the_repo_and_unknown_repo_runs_in_scratch() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let cfg = cfg_with_repo(dir.path());
        let review = plan(&card(CardKind::Review, Some("me/x")), &cfg, &paths);
        assert_eq!(review.cwd, dir.path().join("x"));
        assert!(review.worktree_to_create.is_none());
        let unknown = plan(&card(CardKind::Code, Some("other/y")), &cfg, &paths);
        assert_eq!(unknown.cwd, dir.path().join("scratch"));
    }

    #[test]
    fn card_with_session_resumes_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let mut stopped = card(CardKind::Reply, None);
        stopped.session_id = Some("abc".into());
        let plan = plan(&stopped, &Config::default(), &paths);
        assert!(plan.resume);
        assert!(plan.command.ends_with("--resume 'abc'"));
    }

    #[test]
    fn workers_get_the_worker_model_only_when_one_is_set() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let mut cfg = Config {
            worker_chrome: false,
            ..Config::default()
        };
        let without = plan(&card(CardKind::Reply, None), &cfg, &paths);
        assert!(!without.command.contains("--model"));
        cfg.worker_model = Some("claude-opus-5-5".into());
        let with = plan(&card(CardKind::Reply, None), &cfg, &paths);
        assert!(
            with.command
                .starts_with("claude --model 'claude-opus-5-5' --settings ")
        );
    }

    #[test]
    fn workers_connect_to_chrome_unless_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path().to_path_buf());
        let mut cfg = Config::default();
        let on = plan(&card(CardKind::Reply, None), &cfg, &paths);
        assert!(on.command.starts_with("claude --chrome --settings "));
        cfg.worker_chrome = false;
        let off = plan(&card(CardKind::Reply, None), &cfg, &paths);
        assert!(!off.command.contains("--chrome"));
    }

    #[test]
    fn settings_register_every_hook_and_a_long_gate_timeout() {
        let value = settings_json(Path::new("/bin/pushpak"));
        for event in HOOK_EVENTS {
            let command = value["hooks"][event][0]["hooks"][0]["command"]
                .as_str()
                .unwrap();
            assert_eq!(command, format!("'/bin/pushpak' hook {event}"));
        }
        assert_eq!(
            value["hooks"]["PreToolUse"][0]["hooks"][0]["timeout"],
            json!(GATE_TIMEOUT_SECS)
        );
    }

    #[test]
    fn brief_adds_source_link_once() {
        let c = card(CardKind::Review, None);
        assert_eq!(
            compose_brief(&c),
            "/pr-ready 7\n\nSource: https://github.com/me/x/pull/7"
        );
    }
}
