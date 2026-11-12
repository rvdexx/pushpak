mod accounts;
mod app;
mod apps;
mod board;
mod boards;
mod boot;
mod collector;
mod config;
mod config_edit;
mod filter;
mod gate;
mod gmail;
mod imap;
mod launcher;
mod migrate;
mod model;
mod outbox;
mod paths;
mod projects;
mod protocol;
mod screen;
mod server;
mod slack;
mod sources;
mod store;
mod tmux;
mod ui;
mod watch;
mod web;
mod worker;

use std::process::Command;
use std::sync::mpsc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use crate::app::App;
use crate::config::Config;
use crate::model::{Card, CardKind, CardState};
use crate::paths::Paths;
use crate::store::Store;

#[derive(Parser)]
#[command(
    name = "pushpak",
    about = "Collect your work into cards and run each card in its own Claude worker"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = "Write a default config file")]
    Init,
    #[command(about = "Collect and rank your work once, and print the cards")]
    Refresh,
    #[command(about = "Add four demo cards")]
    Demo,
    #[command(about = "Sign in to services pushpak reads directly")]
    Auth {
        #[command(subcommand)]
        target: AuthTarget,
    },
    #[command(about = "The phone app served over Tailscale")]
    Web {
        #[command(subcommand)]
        target: WebTarget,
    },
    #[command(about = "Used by worker hooks; not for direct use")]
    Hook { event: String },
    #[command(about = "Worker MCP server; not for direct use")]
    Mcp {
        #[arg(long)]
        card: String,
    },
}

#[derive(Subcommand)]
enum WebTarget {
    #[command(
        about = "Turn on the phone app: save this Mac's tailnet name and your login, and print the tailscale serve command"
    )]
    Setup,
}

#[derive(Subcommand)]
enum AuthTarget {
    #[command(
        about = "Sign in to Gmail: --imap with an app password, or Google OAuth in the browser; --logout removes both"
    )]
    Gmail {
        #[arg(
            long,
            help = "Use IMAP with a Google app password (no Google Cloud console needed)"
        )]
        imap: bool,
        #[arg(long, help = "Remove every saved Gmail sign-in from the Keychain")]
        logout: bool,
    },
    #[command(
        about = "Save a Slack user token (xoxp-, search:read scope) so the refresh can search Slack itself; --logout deletes it"
    )]
    Slack {
        #[arg(long, help = "Delete the saved Slack token from the Keychain")]
        logout: bool,
    },
    #[command(about = "Show which services are signed in")]
    Status,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let worker_side = matches!(cli.command, Some(Cmd::Hook { .. } | Cmd::Mcp { .. }));
    if !worker_side && std::env::var_os("PUSHPAK_HOME").is_none() {
        move_cockpit_data()?;
    }
    let paths = Paths::resolve()?;
    match cli.command {
        None => open_board(paths),
        Some(Cmd::Init) => init(&paths),
        Some(Cmd::Refresh) => refresh_once(&paths),
        Some(Cmd::Demo) => seed_demo(&paths),
        Some(Cmd::Auth { target }) => auth(&paths, target),
        Some(Cmd::Web {
            target: WebTarget::Setup,
        }) => web::setup::run(&paths),
        Some(Cmd::Hook { event }) => {
            let rules = Config::load(&paths.config_file).unwrap_or_default().outward;
            worker::run_hook(
                &event,
                &worker::socket_from_env(&paths.socket),
                &outbox::path_from_env(&paths.outbox),
                &rules,
            )
        }
        Some(Cmd::Mcp { card }) => worker::run_mcp(
            &card,
            &worker::socket_from_env(&paths.socket),
            &outbox::path_from_env(&paths.outbox),
        ),
    }
}

fn move_cockpit_data() -> Result<()> {
    let Some(home) = dirs::home_dir() else {
        return Ok(());
    };
    for note in migrate::from_cockpit(&home)? {
        eprintln!("{note}");
    }
    Ok(())
}

fn open_board(paths: Paths) -> Result<()> {
    paths.ensure()?;
    let cfg = Config::load(&paths.config_file)?;
    let exe = std::env::current_exe()?.canonicalize()?;
    Command::new("tmux")
        .arg("-V")
        .output()
        .context("pushpak needs tmux for its workers; install it with brew install tmux")?;
    let store = Store::open(&paths.db_file)?;
    let (tx, rx) = mpsc::channel();
    server::start(&paths.socket, tx.clone())?;
    let web_cfg = cfg.web.clone();
    let back_key = match std::env::var("TMUX_PANE") {
        Ok(board_pane) if tmux::inside_tmux() => {
            Some(tmux::bind_back_key(&cfg.session_prefix, Some(&board_pane))?)
        }
        _ => None,
    };
    let mut app = App::new(cfg, paths.clone(), store, exe, true)?;
    if web_cfg.enabled {
        start_web(&mut app, web_cfg, tx, &paths);
    }
    let result = ui::run(&mut app, rx);
    if let Some(key) = back_key {
        let _ = key.restore();
    }
    let _ = std::fs::remove_file(&paths.socket);
    result
}

fn start_web(
    app: &mut App,
    cfg: config::WebConfig,
    events: mpsc::Sender<server::Incoming>,
    paths: &Paths,
) {
    let hub = web::Hub::new();
    let port = cfg.port;
    let push = cfg.push;
    let contact = web::setup::url(&cfg.host);
    let ctx = web::Context::new(cfg, hub.clone(), events, paths.db_file.clone());
    match web::start(ctx) {
        Ok(_) => {
            app.web = Some(hub);
            if push {
                app.pusher = Some(web::push::Pusher::start(paths.db_file.clone(), contact));
            }
            app.publish_web();
        }
        Err(err) => app.say(format!(
            "Phone app is off: could not listen on port {port} ({err:#})"
        )),
    }
}

fn init(paths: &Paths) -> Result<()> {
    paths.ensure()?;
    if Config::write_default(&paths.config_file)? {
        println!(
            "Wrote {}. Fill in collector.about_me, collector.skill_hints, gmail.account and repos, then run pushpak.",
            paths.config_file.display()
        );
    } else {
        println!("{} already exists.", paths.config_file.display());
    }
    Ok(())
}

const SLACK_TOKEN_STEPS: &str = "To make a Slack user token:
  1. Open https://api.slack.com/apps and create an app from scratch in your workspace.
  2. Under OAuth & Permissions, add the User Token Scope search:read.
  3. Install the app to the workspace (your admin may need to approve it).
  4. Copy the User OAuth Token. It starts with xoxp-.
Pushpak only searches with it. It never posts.";

fn auth(paths: &Paths, target: AuthTarget) -> Result<()> {
    let cfg = Config::load(&paths.config_file)?;
    match target {
        AuthTarget::Gmail { logout: true, .. } => {
            let removed = gmail::logout(&cfg.gmail)? | imap::logout(&cfg.gmail)?;
            println!(
                "{}",
                if removed {
                    "Gmail sign-in removed from the Keychain."
                } else {
                    "There was no Gmail sign-in to remove."
                }
            );
        }
        AuthTarget::Gmail { imap: true, .. } => {
            println!(
                "Create an app password at https://myaccount.google.com/apppasswords while signed in as {}.",
                cfg.gmail.account
            );
            let password =
                rpassword::prompt_password("Paste the 16-letter app password (hidden): ")?;
            let found = imap::save_login(&cfg.gmail, &password)?;
            println!(
                "Signed in to Gmail over IMAP as {}. {found} matching threads right now. The app password is in the macOS Keychain (service pushpak-gmail-imap).",
                cfg.gmail.account
            );
        }
        AuthTarget::Gmail { .. } => {
            let email = gmail::login(&cfg.gmail)?;
            println!(
                "Signed in to Gmail as {email}. Read-only access; the token is in the macOS Keychain (service pushpak-gmail)."
            );
        }
        AuthTarget::Slack { logout: true } => {
            println!(
                "{}",
                if slack::logout()? {
                    "Slack token removed from the Keychain."
                } else {
                    "There was no Slack token to remove."
                }
            );
        }
        AuthTarget::Slack { logout: false } => {
            println!("{SLACK_TOKEN_STEPS}");
            let token = rpassword::prompt_password("Paste the User OAuth Token (hidden): ")?;
            let me = slack::save_token(&token)?;
            println!(
                "Saved. The token works for {} on {}. It is in the macOS Keychain (service pushpak-slack).",
                me.user, me.team
            );
        }
        AuthTarget::Status => {
            let state = if imap::has_login(&cfg.gmail) {
                "signed in with an IMAP app password"
            } else if gmail::has_login(&cfg.gmail) {
                "signed in with Google OAuth"
            } else {
                "no direct sign-in (run pushpak auth gmail --imap); the refresh reads with the claude.ai connector"
            };
            println!("Gmail {}: {state}", cfg.gmail.account);
            let slack_state = if slack::has_token() {
                "token saved"
            } else {
                "no token (run pushpak auth slack)"
            };
            println!(
                "Slack: {slack_state}; the refresh reads with the {}",
                match cfg.slack.mode {
                    config::SlackMode::Token => "token",
                    config::SlackMode::Connector => "claude.ai connector",
                }
            );
            let swap = apps::detect(&apps::CLAUDE_SWAP, cfg.accounts.cswap_command.as_deref());
            println!(
                "Claude accounts: {}",
                match swap {
                    apps::AppState::Installed { version, .. } if cfg.accounts.enabled => {
                        format!("claude-swap {version}; pick the account in Settings → Accounts")
                    }
                    apps::AppState::Installed { .. } => {
                        "claude-swap is installed, but account switching is off".to_string()
                    }
                    _ => "claude-swap is not installed (Settings → Apps)".to_string(),
                }
            );
        }
    }
    Ok(())
}

fn refresh_once(paths: &Paths) -> Result<()> {
    paths.ensure()?;
    let mut cfg = Config::load(&paths.config_file)?;
    let mut store = Store::open(&paths.db_file)?;
    cfg.accounts.run_as = app::saved_run_as(&cfg, &store)?;
    match &cfg.accounts.run_as {
        Some(run) => println!("Collecting as {} through claude-swap …", run.email),
        None => println!("Collecting with {} …", cfg.claude_command),
    }
    let all_boards = boards::resolve(&cfg);
    for board in &all_boards {
        if all_boards.len() > 1 {
            println!("Board {}", board.name);
        }
        refresh_board_once(&mut store, paths, &cfg, &all_boards, board)?;
    }
    Ok(())
}

fn refresh_board_once(
    store: &mut Store,
    paths: &Paths,
    cfg: &Config,
    all_boards: &[boards::Board],
    board: &boards::Board,
) -> Result<()> {
    let board_cfg = board.effective_config(cfg);
    let tracked: Vec<Card> = store
        .cards()?
        .into_iter()
        .filter(|card| card.board_key() == board.key)
        .collect();
    let collector_dir = paths.state_dir.join("collector");
    let cwd = if board.is_main() {
        collector_dir
    } else {
        collector_dir.join(&board.key)
    };
    let collected = collector::run(&board_cfg, &tracked, &cwd)?;
    let outcome = app::apply_refresh(store, paths, all_boards, &board.key, &collected)?;
    for note in &collected.notes {
        println!("note: {note}");
    }
    for item in &collected.items {
        println!(
            "{:>3} {:<7} {:<7} {}  — {}",
            item.rank,
            item.source,
            item.kind.as_str(),
            item.title,
            item.reason
        );
    }
    for title in &outcome.finished_while_running {
        println!("finished outside while a worker still runs: {title}");
    }
    println!(
        "{} new, {} changed outside, {} gone, {} confirmed done. ${:.2}, {} s",
        outcome.report.added,
        outcome.changed,
        outcome.report.dropped,
        outcome.confirmed,
        collected.cost_usd,
        collected.duration_ms / 1000
    );
    Ok(())
}

fn seed_demo(paths: &Paths) -> Result<()> {
    paths.ensure()?;
    let store = Store::open(&paths.db_file)?;
    let demo = [
        (
            "demo:1",
            "github",
            "Review: cache the avatar thumbnails",
            CardKind::Review,
            CardState::Inbox,
            "Sam asked for your review yesterday; it blocks their next PR.",
        ),
        (
            "demo:2",
            "jira",
            "Fix the time zone bug in recurring reminders",
            CardKind::Code,
            CardState::Inbox,
            "Two users reported reminders one hour late after the clock change.",
        ),
        (
            "demo:3",
            "slack",
            "Answer Lena about the export file format",
            CardKind::Reply,
            CardState::Inbox,
            "Lena asked a direct question 3 hours ago.",
        ),
        (
            "demo:4",
            "gmail",
            "Reply to the design studio about the new icons",
            CardKind::Reply,
            CardState::Inbox,
            "They need your choice by Friday.",
        ),
    ];
    for (rank, (id, source, title, kind, state, reason)) in demo.into_iter().enumerate() {
        store.insert_card(&Card {
            id: id.into(),
            source: source.into(),
            title: title.into(),
            url: String::new(),
            rank: rank as i64 + 1,
            reason: reason.into(),
            kind,
            repo: None,
            brief: format!("Demo card: {title}. Say hello, call report_status with state=working and step=demo, then state=done."),
            brief_edited: false,
            state,
            autonomy: None,
            worktree: None,
            window: None,
            session_id: None,
            step: None,
            outside_status: String::new(),
            moved_at: None,
            account: None,
            updated_at: String::new(),
            board: boards::MAIN_BOARD.to_string(),
        })?;
    }
    println!("Added 4 demo cards to {}", paths.db_file.display());
    Ok(())
}
