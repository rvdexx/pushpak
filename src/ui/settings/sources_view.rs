use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::{SettingsScreen, Status};
use crate::app::App;
use crate::config::SlackMode;
use crate::config_edit::Value;
use crate::sources::{ATLASSIAN_CONNECTORS, GmailReader, Health, SOURCES, Source};
use crate::ui::{Action, dim, palette, pill};

const GMAIL_PARTS: [SourcePart; 6] = [
    SourcePart::Use,
    SourcePart::ReadWith,
    SourcePart::Test,
    SourcePart::AppPassword,
    SourcePart::GoogleSignIn,
    SourcePart::SignOut,
];
const SLACK_PARTS: [SourcePart; 5] = [
    SourcePart::Use,
    SourcePart::ReadWith,
    SourcePart::Test,
    SourcePart::SlackToken,
    SourcePart::ForgetSlackToken,
];
const BASIC_PARTS: [SourcePart; 3] = [SourcePart::Use, SourcePart::ReadWith, SourcePart::Test];
const STATUS_WIDTH: usize = 7;
const NAME_WIDTH: usize = 13;
const READER_WIDTH: usize = 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourcePart {
    Use,
    ReadWith,
    Test,
    AppPassword,
    GoogleSignIn,
    SignOut,
    SlackToken,
    ForgetSlackToken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum SignIn {
    GmailAppPassword,
    GmailGoogle,
    SlackToken,
}

impl SignIn {
    pub(in crate::ui) fn auth_args(self) -> &'static [&'static str] {
        match self {
            SignIn::GmailAppPassword => &["auth", "gmail", "--imap"],
            SignIn::GmailGoogle => &["auth", "gmail"],
            SignIn::SlackToken => &["auth", "slack"],
        }
    }

    pub(in crate::ui) fn source(self) -> Source {
        match self {
            SignIn::SlackToken => Source::Slack,
            SignIn::GmailAppPassword | SignIn::GmailGoogle => Source::Gmail,
        }
    }
}

pub(super) fn parts(source: Source) -> &'static [SourcePart] {
    match source {
        Source::Gmail => &GMAIL_PARTS,
        Source::Slack => &SLACK_PARTS,
        _ => &BASIC_PARTS,
    }
}

impl SourcePart {
    pub(super) fn label(self) -> &'static str {
        match self {
            SourcePart::Use => "Use as a source",
            SourcePart::ReadWith => "Read with",
            SourcePart::Test => "Test",
            SourcePart::AppPassword => "App password",
            SourcePart::GoogleSignIn => "Google sign-in",
            SourcePart::SignOut => "Sign out",
            SourcePart::SlackToken => "Slack token",
            SourcePart::ForgetSlackToken => "Forget token",
        }
    }
}

pub(super) fn health_spans(app: &App, source: Source) -> Vec<Span<'static>> {
    if app.checking.contains(&source) {
        return vec![Span::styled("… checking", Style::new().fg(palette::YELLOW))];
    }
    match app.source_health.get(&source) {
        Some(Health {
            ok: true,
            detail,
            at,
        }) => vec![
            Span::styled("✓ ", Style::new().fg(palette::GREEN)),
            dim(format!("{} ", at.format("%H:%M"))),
            Span::styled(detail.clone(), Style::new().fg(palette::GREEN)),
        ],
        Some(Health { detail, at, .. }) => vec![
            Span::styled("✕ ", Style::new().fg(palette::RED)),
            dim(format!("{} ", at.format("%H:%M"))),
            Span::styled(detail.clone(), Style::new().fg(palette::RED)),
        ],
        None => vec![dim("not checked yet · t to test")],
    }
}

pub(super) fn has_problem(app: &App) -> bool {
    SOURCES.into_iter().any(|source| {
        source.enabled(&app.cfg) && app.source_health.get(&source).is_some_and(|h| !h.ok)
    })
}

fn on_off(on: bool) -> Span<'static> {
    if on {
        Span::styled(
            format!("{:<STATUS_WIDTH$}", "● on"),
            Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
        )
    } else {
        dim(format!("{:<STATUS_WIDTH$}", "○ off"))
    }
}

pub(super) fn list_line(app: &App, source: Source, selected: bool) -> Line<'static> {
    let name_style = if selected {
        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(palette::DIM)
    };
    let mut spans = vec![
        Span::styled(format!("{:<NAME_WIDTH$}", source.title()), name_style),
        on_off(source.enabled(&app.cfg)),
        dim(format!(
            "{:<READER_WIDTH$}",
            source.reader(&app.cfg, app.gmail_reader())
        )),
    ];
    if source.enabled(&app.cfg) {
        spans.extend(health_spans(app, source));
    }
    Line::from(spans)
}

fn in_use(active: bool) -> Span<'static> {
    if active {
        Span::styled("✓ in use", Style::new().fg(palette::GREEN))
    } else {
        dim("Enter to sign in")
    }
}

impl SettingsScreen {
    pub(super) fn part_spans(
        &self,
        app: &App,
        source: Source,
        part: SourcePart,
    ) -> Vec<Span<'static>> {
        let reader = app.gmail_reader();
        match part {
            SourcePart::Use => vec![on_off(source.enabled(&app.cfg))],
            SourcePart::ReadWith if matches!(source, Source::Atlassian | Source::Slack) => vec![
                dim("‹ "),
                Span::styled(
                    source.reader(&app.cfg, app.gmail_reader()),
                    Style::new().fg(palette::CYAN).add_modifier(Modifier::BOLD),
                ),
                dim(" ›"),
            ],
            SourcePart::ReadWith => vec![Span::styled(
                source.reader(&app.cfg, app.gmail_reader()),
                Style::new().fg(palette::TEXT),
            )],
            SourcePart::Test => health_spans(app, source),
            SourcePart::AppPassword => vec![in_use(reader == GmailReader::AppPassword)],
            SourcePart::GoogleSignIn => vec![in_use(reader == GmailReader::GoogleSignIn)],
            SourcePart::SignOut if self.remove_armed => {
                vec![pill("Press Enter again to sign out", palette::RED)]
            }
            SourcePart::SignOut if reader == GmailReader::Connector => {
                vec![dim("no sign-in saved")]
            }
            SourcePart::SignOut => vec![Span::styled(
                "Remove saved Gmail sign-ins",
                Style::new().fg(palette::RED),
            )],
            SourcePart::SlackToken if app.slack_token_saved() => {
                vec![Span::styled(
                    "✓ saved in the Keychain",
                    Style::new().fg(palette::GREEN),
                )]
            }
            SourcePart::SlackToken => vec![dim("Enter to add a token")],
            SourcePart::ForgetSlackToken if self.remove_armed => {
                vec![pill("Press Enter again to forget the token", palette::RED)]
            }
            SourcePart::ForgetSlackToken if !app.slack_token_saved() => {
                vec![dim("no token saved")]
            }
            SourcePart::ForgetSlackToken => vec![Span::styled(
                "Delete the saved token",
                Style::new().fg(palette::RED),
            )],
        }
    }

    pub(super) fn source_help(app: &App, source: Source) -> (String, &'static str) {
        let last_check = match app.source_health.get(&source) {
            Some(health) if !health.ok => format!(" Last check failed: {}", health.detail),
            _ => String::new(),
        };
        (
            format!(
                "{} gives the refresh {}. Read with: {}.{last_check}",
                source.title(),
                source.gives(),
                source.reader(&app.cfg, app.gmail_reader())
            ),
            "Enter to open · space to turn on or off · t to test",
        )
    }

    pub(super) fn part_help(
        &self,
        app: &App,
        source: Source,
        part: SourcePart,
    ) -> (String, &'static str) {
        let title = source.title();
        let reader = app.gmail_reader();
        match (part, source) {
            (SourcePart::Use, _) => (
                format!("When this is off, the refresh does not read {title} and does not get its {title} tools."),
                "←→ or Enter to switch · saves at once",
            ),
            (SourcePart::ReadWith, Source::GitHub) => (
                "The refresh runs read-only gh commands. If gh is not signed in, run gh auth login in a terminal.".into(),
                "t to test",
            ),
            (SourcePart::ReadWith, Source::Atlassian) => (
                "Pick the claude.ai connector that is signed in. The refresh reads Jira with it. Approvals hold Jira writes from every Atlassian connector.".into(),
                "←→ to pick · saves at once",
            ),
            (SourcePart::ReadWith, Source::Slack) => (
                format!(
                    "Connector: the refresh reads Slack through the claude.ai Slack connector. Slack token: Pushpak searches Slack itself with your user token and gives the refresh the messages as data. Workers still post only through the connector, with your approval.{}",
                    if app.cfg.slack.mode == SlackMode::Token && !app.slack_token_saved() {
                        " No token is saved yet, so the refresh still uses the connector. Add one below."
                    } else {
                        ""
                    }
                ),
                "←→ to pick · saves at once",
            ),
            (SourcePart::ReadWith, Source::Gmail) => (
                "With a sign-in below, Pushpak reads mail itself, read-only (app password first, then Google). With no sign-in, the refresh uses the claude.ai Gmail connector.".into(),
                "Use the sign-in rows below to change it",
            ),
            (SourcePart::Test, Source::GitHub) => (
                "Runs gh auth status.".into(),
                "Enter or t to test",
            ),
            (SourcePart::Test, Source::Gmail) if reader != GmailReader::Connector => (
                format!("Reads your inbox once with the {}.", reader.label().to_lowercase()),
                "Enter or t to test",
            ),
            (SourcePart::Test, Source::Slack) if app.cfg.slack.mode == SlackMode::Token => (
                "Signs in with the token and runs the searches once.".into(),
                "Enter or t to test",
            ),
            (SourcePart::Test, _) => (
                format!("Asks the light model to call one read-only {title} tool. It takes up to a minute and costs about a cent."),
                "Enter or t to test",
            ),
            (SourcePart::AppPassword, _) => (
                "Pauses the board and asks for a Google app password in this terminal. Pushpak checks it before it saves it in the Keychain.".into(),
                "Enter to start",
            ),
            (SourcePart::GoogleSignIn, _) => (
                "Pauses the board and opens Google sign-in in your browser. It needs a Desktop OAuth client file (see the README).".into(),
                "Enter to start",
            ),
            (SourcePart::SlackToken, _) => (
                "Pauses the board and asks for a Slack user token (xoxp-) in this terminal. To make one: create an app at api.slack.com/apps, add the search:read user token scope, install it, and copy the User OAuth Token. Pushpak checks the token before it saves it in the Keychain.".into(),
                "Enter to start",
            ),
            (SourcePart::ForgetSlackToken, _) => (
                "Deletes the saved Slack token from the Keychain. Slack then reads through the connector.".into(),
                "Enter twice to forget it",
            ),
            (SourcePart::SignOut, _) => (
                "Deletes the saved app password and Google token from the Keychain. The refresh then uses the claude.ai Gmail connector.".into(),
                "Enter twice to sign out",
            ),
        }
    }

    pub(super) fn toggle_source(&mut self, app: &mut App, source: Source) {
        let turning_on = !source.enabled(&app.cfg);
        let mut list: Vec<String> = app
            .cfg
            .collector
            .sources
            .iter()
            .filter(|key| key.as_str() != source.key())
            .cloned()
            .collect();
        if turning_on {
            list.push(source.key().to_string());
        }
        self.save(app, &["collector", "sources"], Some(Value::List(list)));
    }

    pub(super) fn change_source(
        &mut self,
        app: &mut App,
        source: Source,
        part: SourcePart,
        step: i64,
    ) {
        match (part, source) {
            (SourcePart::Use, _) => self.toggle_source(app, source),
            (SourcePart::ReadWith, Source::Atlassian) => {
                let count = ATLASSIAN_CONNECTORS.len() as i64;
                let now = ATLASSIAN_CONNECTORS
                    .iter()
                    .position(|(id, _)| *id == app.cfg.atlassian.connector)
                    .unwrap_or(0) as i64;
                let next = ATLASSIAN_CONNECTORS[(now + step).rem_euclid(count) as usize].0;
                if self.save(
                    app,
                    &["atlassian", "connector"],
                    Some(Value::Text(next.to_string())),
                ) {
                    app.clear_health(Source::Atlassian);
                }
            }
            (SourcePart::ReadWith, Source::Slack) => {
                let next = match app.cfg.slack.mode {
                    SlackMode::Connector => "token",
                    SlackMode::Token => "connector",
                };
                self.set_slack_mode(app, next);
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn set_slack_mode(&mut self, app: &mut App, mode: &str) {
        if self.save(app, &["slack", "mode"], Some(Value::Text(mode.to_string()))) {
            app.clear_health(Source::Slack);
        }
    }

    fn forget_slack_token(&mut self, app: &mut App) {
        if !app.slack_token_saved() {
            return;
        }
        if !self.remove_armed {
            self.remove_armed = true;
            return;
        }
        self.remove_armed = false;
        match crate::slack::logout() {
            Ok(_) => {
                app.forget_slack_token();
                if app.cfg.slack.mode == SlackMode::Token {
                    self.set_slack_mode(app, "connector");
                }
                self.status = Some(Status {
                    text: "forgot the Slack token ✓".into(),
                    ok: true,
                });
            }
            Err(err) => self.fail(format!("Could not delete the token: {err:#}")),
        }
    }

    pub(super) fn activate_source_part(
        &mut self,
        app: &mut App,
        source: Source,
        part: SourcePart,
    ) -> Action {
        match part {
            SourcePart::Use | SourcePart::ReadWith => self.change_source(app, source, part, 1),
            SourcePart::Test => app.check_source(source),
            SourcePart::AppPassword => return Action::SignIn(SignIn::GmailAppPassword),
            SourcePart::GoogleSignIn => return Action::SignIn(SignIn::GmailGoogle),
            SourcePart::SignOut => self.sign_out_gmail(app),
            SourcePart::SlackToken => return Action::SignIn(SignIn::SlackToken),
            SourcePart::ForgetSlackToken => self.forget_slack_token(app),
        }
        Action::Nothing
    }

    fn sign_out_gmail(&mut self, app: &mut App) {
        if app.gmail_reader() == GmailReader::Connector {
            return;
        }
        if !self.remove_armed {
            self.remove_armed = true;
            return;
        }
        self.remove_armed = false;
        let removed = crate::gmail::logout(&app.cfg.gmail)
            .and_then(|oauth| crate::imap::logout(&app.cfg.gmail).map(|imap| oauth | imap));
        match removed {
            Ok(_) => {
                app.forget_gmail_reader();
                app.clear_health(Source::Gmail);
                self.status = Some(Status {
                    text: "signed out of Gmail ✓".into(),
                    ok: true,
                });
            }
            Err(err) => self.fail(format!("Could not sign out: {err:#}")),
        }
    }
}
