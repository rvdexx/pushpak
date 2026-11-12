use chrono::Local;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::{Field, LABEL_WIDTH, Row, SettingsScreen, Status};
use crate::accounts::Window;
use crate::app::App;
use crate::apps::{self, APPS, AppState, CLAUDE_SWAP, ExternalApp};
use crate::ui::{Action, dim, one_line, palette, pill, usage_spans};

const EMAIL_WIDTH: usize = 28;
const ACTIVE_MARK: &str = " ACTIVE ";
const VERSION_LIMIT: usize = 16;

pub(super) fn rows(app: &App) -> Vec<Row> {
    let mut rows = vec![Row::Setting(Field::AccountsEnabled)];
    if !app.cfg.accounts.enabled {
        return rows;
    }
    if !matches!(app.app_state(&CLAUDE_SWAP), AppState::Installed { .. }) {
        rows.push(Row::App(CLAUDE_SWAP.key()));
        return rows;
    }
    rows.extend(
        app.accounts
            .accounts
            .iter()
            .map(|a| Row::Account(a.email.clone())),
    );
    rows.extend([
        Row::Setting(Field::AutoSwitch),
        Row::Setting(Field::SwitchAt),
        Row::Setting(Field::PollMinutes),
        Row::RefreshUsage,
    ]);
    rows
}

pub(super) fn app_rows() -> Vec<Row> {
    APPS.iter().map(|a| Row::App(a.key())).collect()
}

fn is_active(app: &App, email: &str) -> bool {
    app.active_email().as_deref() == Some(email)
}

pub(super) fn account_line(app: &App, email: &str, selected: bool) -> Line<'static> {
    let Some(account) = app.accounts.accounts.iter().find(|a| a.email == email) else {
        return Line::default();
    };
    let name_style = if selected {
        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(palette::DIM)
    };
    let mut spans = vec![Span::styled(
        format!(
            "{:<EMAIL_WIDTH$}",
            one_line(&app.account_label(email), EMAIL_WIDTH - 2)
        ),
        name_style,
    )];
    if is_active(app, email) {
        spans.push(pill(ACTIVE_MARK.trim(), palette::ORANGE));
    } else {
        spans.push(Span::raw(" ".repeat(ACTIVE_MARK.len())));
    }
    spans.extend(usage_spans(&account.usage, app.cfg.accounts.switch_at));
    Line::from(spans)
}

pub(super) fn refresh_line(app: &App, selected: bool) -> Line<'static> {
    let value = if app.accounts.polling {
        Span::styled("checking…", Style::new().fg(palette::YELLOW))
    } else {
        dim("Enter to check now")
    };
    Line::from(vec![
        SettingsScreen::label("Refresh usage", selected),
        value,
    ])
}

fn state_spans(state: &AppState) -> Vec<Span<'static>> {
    match state {
        AppState::Installed { version, .. } => vec![
            Span::styled("● Installed", Style::new().fg(palette::GREEN)),
            dim(format!(" {}", one_line(version, VERSION_LIMIT))),
        ],
        AppState::Missing => vec![dim("○ Not installed")],
        AppState::NeedsTool(tool) => vec![Span::styled(
            format!("✕ Needs {tool}"),
            Style::new().fg(palette::RED),
        )],
    }
}

pub(super) fn app_line(app: &App, key: &str, selected: bool) -> Line<'static> {
    let Some(external) = apps::by_key(key) else {
        return Line::default();
    };
    let state = app.app_state(external);
    let title = if matches!(state, AppState::Installed { .. }) {
        external.title().to_string()
    } else {
        format!("+ Install {}", external.title())
    };
    let title_span = if selected || !matches!(state, AppState::Missing) {
        SettingsScreen::label(&title, selected)
    } else {
        Span::styled(
            format!("{title:<LABEL_WIDTH$}"),
            Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
        )
    };
    let mut spans = vec![title_span];
    spans.extend(state_spans(&state));
    Line::from(spans)
}

fn reset_text(name: &str, window: &Option<Window>) -> Option<String> {
    let at = window.as_ref()?.resets_at?.with_timezone(&Local);
    Some(format!("{name} resets {}", at.format("%a %H:%M")))
}

pub(super) fn account_help(app: &App, email: &str) -> (String, &'static str) {
    let Some(account) = app.accounts.accounts.iter().find(|a| a.email == email) else {
        return (String::new(), "");
    };
    let how = if is_active(app, email) {
        "This is the active account"
    } else {
        "Enter to make it the active account"
    };
    if !account.usage.is_live() {
        return (
            format!(
                "{email}: {}. The usage shown is the last known value, so Pushpak never switches to it by itself. To fix it, sign in to Claude Code as this account (/login), then run cswap add.",
                account.usage.status_label()
            ),
            how,
        );
    }
    let resets: Vec<String> = [
        reset_text("5h", &account.usage.five_hour),
        reset_text("7d", &account.usage.seven_day),
    ]
    .into_iter()
    .flatten()
    .collect();
    let org = if account.org.is_empty() {
        String::new()
    } else {
        format!(" · {}", account.org)
    };
    (
        format!(
            "{email}{org}. {}. New workers and refreshes use the active account; running workers keep the account they started on.",
            if resets.is_empty() {
                "No reset times reported".to_string()
            } else {
                resets.join(", ")
            }
        ),
        how,
    )
}

pub(super) fn refresh_help(app: &App) -> (String, &'static str) {
    let about = match &app.accounts.last_error {
        Some(err) => format!("The last check failed: {err}"),
        None => format!(
            "Asks claude-swap for fresh usage now. Pushpak also checks every {} minutes.",
            app.cfg.accounts.poll_minutes
        ),
    };
    (about, "Enter to check now")
}

pub(super) fn app_help(app: &App, key: &str) -> (String, &'static str) {
    let Some(external) = apps::by_key(key) else {
        return (String::new(), "");
    };
    let installer = external.installer();
    match app.app_state(external) {
        AppState::Installed { path, .. } => (
            format!("{} Installed at {}.", external.about(), path.display()),
            "Enter to update it",
        ),
        AppState::Missing => (
            format!("{} {}", external.about(), external.homepage()),
            "Enter to install it in this terminal · Pushpak comes back when it is done",
        ),
        AppState::NeedsTool(tool) => (
            format!(
                "{} It installs with {tool}, which is not installed. Install {tool} first: {}",
                external.about(),
                installer.needs_hint()
            ),
            "Install the tool above, then come back",
        ),
    }
}

impl SettingsScreen {
    pub(super) fn make_active(&mut self, app: &mut App, email: &str) {
        if is_active(app, email) && app.accounts.saved.is_some() {
            return;
        }
        match app.set_active_account(email, None) {
            Ok(()) => {
                self.status = Some(Status {
                    text: format!("{} active ✓", app.account_label(email)),
                    ok: true,
                });
            }
            Err(err) => self.fail(format!("{err:#}")),
        }
    }

    pub(super) fn install_app(&mut self, app: &mut App, key: &'static str) -> Action {
        let Some(external) = apps::by_key(key) else {
            return Action::Nothing;
        };
        match app.app_state(external) {
            AppState::NeedsTool(tool) => {
                self.fail(format!(
                    "{} needs {tool}. Install it with: {}",
                    external.title(),
                    external.installer().needs_hint()
                ));
                Action::Nothing
            }
            AppState::Installed { .. } => Action::Install { key, update: true },
            AppState::Missing => Action::Install { key, update: false },
        }
    }
}
