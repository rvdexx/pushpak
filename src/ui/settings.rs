use anyhow::Result;
use chrono::Local;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use super::{Action, autonomy_color, autonomy_label, dim, look, one_line, palette, panel, pill};
use crate::app::{App, View};
use crate::config::{ColorMode, LIGHT_MODEL, OpenIn, ResumeAfterRestart, SymbolMode};
use crate::config_edit::{self, Value};
use crate::model::Autonomy;
use crate::projects;
use crate::sources::{SOURCES, Source};

mod accounts_view;
mod boards_view;
mod sources_view;

use boards_view::BoardPart;
pub(super) use sources_view::SignIn;
use sources_view::SourcePart;

const SIDEBAR_WIDTH: u16 = 26;
const BRANCH_WIDTH: usize = 12;
const LABEL_WIDTH: usize = 24;
const HELP_HEIGHT: u16 = 7;
const LONG_TEXT_PREVIEW: usize = 48;

const MODELS: [(&str, Option<&str>); 5] = [
    ("Claude Code default", None),
    ("Opus 5.5", Some("claude-opus-5-5")),
    ("Sonnet 5.5", Some("claude-sonnet-5-5")),
    ("Haiku 5.5", Some(LIGHT_MODEL)),
    ("Fable 5.1", Some("claude-fable-5-1")),
];

const AUTONOMY_CHOICES: [Autonomy; 3] = [Autonomy::Ask, Autonomy::Autopilot, Autonomy::Autonomous];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    General,
    Autonomy,
    Models,
    Projects,
    Boards,
    Sources,
    Accounts,
    Apps,
    Phone,
}

const SECTIONS: [Section; 9] = [
    Section::General,
    Section::Autonomy,
    Section::Models,
    Section::Projects,
    Section::Boards,
    Section::Sources,
    Section::Accounts,
    Section::Apps,
    Section::Phone,
];

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Autonomy => "Autonomy",
            Section::Models => "Models",
            Section::Projects => "Projects",
            Section::Boards => "Boards",
            Section::Sources => "Sources",
            Section::Accounts => "Accounts",
            Section::Apps => "Apps",
            Section::Phone => "Phone",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "◐",
            Section::Autonomy => "◆",
            Section::Models => "✦",
            Section::Projects => "▣",
            Section::Boards => "▤",
            Section::Sources => "⇄",
            Section::Accounts => "◉",
            Section::Apps => "▦",
            Section::Phone => "▯",
        }
    }

    fn accent(self) -> Color {
        match self {
            Section::General => palette::BLUE,
            Section::Autonomy => palette::YELLOW,
            Section::Models => palette::MAGENTA,
            Section::Projects => palette::GREEN,
            Section::Boards => palette::MAGENTA,
            Section::Sources => palette::CYAN,
            Section::Accounts => palette::ORANGE,
            Section::Apps => palette::BLUE,
            Section::Phone => palette::GREEN,
        }
    }

    fn fields(self) -> &'static [Field] {
        match self {
            Section::General => &[
                Field::MaxWorkers,
                Field::RefreshMinutes,
                Field::WorkStart,
                Field::WorkEnd,
                Field::WeekdaysOnly,
                Field::OpenIn,
                Field::WorkerChrome,
                Field::ResumeAfterRestart,
                Field::TerminalColors,
                Field::TerminalSymbols,
                Field::AboutMe,
                Field::SkillHints,
                Field::ExtraInstructions,
            ],
            Section::Autonomy => &[Field::GlobalAutonomy, Field::AutopilotAsks],
            Section::Models => &[Field::WorkerModel, Field::RefreshModel, Field::LightModel],
            Section::Phone => &[
                Field::PhoneEnabled,
                Field::PhonePort,
                Field::PhoneLogin,
                Field::PhonePush,
            ],
            Section::Projects
            | Section::Boards
            | Section::Sources
            | Section::Accounts
            | Section::Apps => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    MaxWorkers,
    RefreshMinutes,
    WorkStart,
    WorkEnd,
    WeekdaysOnly,
    OpenIn,
    WorkerChrome,
    ResumeAfterRestart,
    TerminalColors,
    TerminalSymbols,
    AboutMe,
    SkillHints,
    ExtraInstructions,
    GlobalAutonomy,
    AutopilotAsks,
    WorkerModel,
    RefreshModel,
    LightModel,
    AccountsEnabled,
    AutoSwitch,
    SwitchAt,
    PollMinutes,
    PhoneEnabled,
    PhonePort,
    PhoneLogin,
    PhonePush,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Number {
        min: i64,
        max: i64,
        unit: &'static str,
    },
    Choice,
    Toggle,
    LongText,
    Line,
}

struct Choice {
    label: String,
    stored: Option<String>,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::MaxWorkers => "Workers at once",
            Field::RefreshMinutes => "Refresh every",
            Field::WorkStart => "Work day starts",
            Field::WorkEnd => "Work day ends",
            Field::WeekdaysOnly => "Weekdays only",
            Field::OpenIn => "Enter opens a worker",
            Field::WorkerChrome => "Workers use Chrome",
            Field::ResumeAfterRestart => "After a restart",
            Field::TerminalColors => "Colours",
            Field::TerminalSymbols => "Symbols",
            Field::AboutMe => "About me",
            Field::SkillHints => "Skill hints",
            Field::ExtraInstructions => "Extra ranking notes",
            Field::GlobalAutonomy => "Mode",
            Field::AutopilotAsks => "Autopilot still asks",
            Field::WorkerModel => "Workers",
            Field::RefreshModel => "Refresh",
            Field::LightModel => "Light tasks",
            Field::AccountsEnabled => "Use account switching",
            Field::AutoSwitch => "Switch automatically",
            Field::SwitchAt => "Switch at",
            Field::PollMinutes => "Check usage every",
            Field::PhoneEnabled => "Phone app",
            Field::PhonePort => "Local port",
            Field::PhoneLogin => "Allowed login",
            Field::PhonePush => "Notifications",
        }
    }

    fn help(self, app: &App) -> String {
        match self {
            Field::MaxWorkers => "How many Claude workers may run at the same time. Cards you start beyond this wait in the queue and start by themselves when a worker finishes.".into(),
            Field::RefreshMinutes => "How often the board collects and ranks your work during work hours. Press r on the board to refresh at any time.".into(),
            Field::WorkStart | Field::WorkEnd => "Automatic refreshes only run inside your work hours. Hours use the 24-hour clock.".into(),
            Field::WeekdaysOnly => "When on, automatic refreshes skip Saturday and Sunday.".into(),
            Field::OpenIn => "Where Enter opens a running worker: inside the board's own terminal (prefix then b comes back), or in a new Ghostty window. w always opens a new window.".into(),
            Field::TerminalColors => format!("How the board draws colours. Auto uses full colour in Ghostty, iTerm2, WezTerm, kitty, VS Code and any terminal that announces it (COLORTERM=truecolor), and the 256 standard colours elsewhere, such as Terminal.app. This terminal: {}.", look::describe_colors(&app.cfg.terminal)),
            Field::TerminalSymbols => format!("Rich uses symbols like the lotus. Plain swaps them for simple ones every font has, so columns stay lined up. Auto picks rich only in Ghostty, iTerm2, WezTerm and kitty. This terminal: {}.", look::describe_symbols(&app.cfg.terminal)),
            Field::ResumeAfterRestart => "What happens to workers that were running when the computer shut down. Ask shows U to resume them and X to keep them stopped. Resume starts them again by itself with their saved conversation. Off leaves them stopped. Workers over the limit wait in the queue.".into(),
            Field::WorkerChrome => "When on, each new worker starts with --chrome, so it can use your Chrome browser through the Claude in Chrome extension. Running workers keep their setting.".into(),
            Field::AboutMe => "Tells the ranking run who you are, which repos and people matter, and your GitHub login. It shapes every ranking.".into(),
            Field::SkillHints => "Your Claude Code skills and when to use them, for example /pr-ready <n> to drive my PR to merge. Workers get these in their first prompt.".into(),
            Field::ExtraInstructions => "Anything else the ranking run should follow, for example what to skip or what always comes first.".into(),
            Field::GlobalAutonomy => autonomy_meaning(app.global_autonomy).into(),
            Field::AutopilotAsks => "Tools and commands that still wait for your approval in Autopilot mode, one per line. By default this is Slack sends.".into(),
            Field::WorkerModel => "The model each Claude Code worker runs on. Applies to workers you start from now on; running workers keep their model.".into(),
            Field::RefreshModel => "The model that reads your sources and ranks your work. It uses many tools, so a bigger model ranks better. Applies from the next refresh.".into(),
            Field::AccountsEnabled => "Runs new workers and refreshes on the account you pick here, through claude-swap. When off, Pushpak uses your normal Claude login.".into(),
            Field::AutoSwitch => "When the active account reaches the \"Switch at\" level in its 5-hour or 7-day window, Pushpak moves new work to the least-used account that is signed in. Running workers keep their account.".into(),
            Field::SwitchAt => format!("The percent used at which Pushpak switches. {} means it switches when {}% is left.", app.cfg.accounts.switch_at, 100 - app.cfg.accounts.switch_at.min(100)),
            Field::PollMinutes => "How often Pushpak asks claude-swap for each account's usage. The top bar shows the active account's numbers.".into(),
            Field::LightModel => "The model for small jobs with no tools, such as turning your rough idea into a card title and worker prompt. Haiku is quick and cheap.".into(),
            Field::PhoneEnabled => phone_help(app),
            Field::PhonePort => "Pushpak listens on 127.0.0.1 at this port, and tailscale serve passes phone requests to it. A new port applies when Pushpak starts again; run pushpak web setup to print the new serve command.".into(),
            Field::PhoneLogin => "Only this Tailscale login may open the phone app. Requests from another login, or not through tailscale serve, are refused.".into(),
            Field::PhonePush => "Sends a notification to the phone for a new approval, a card that needs you, a finished worker and an account switch. Turn them on in the phone app's Settings. Press t to send a test.".into(),
        }
    }

    fn kind(self) -> Kind {
        match self {
            Field::MaxWorkers => Kind::Number {
                min: 1,
                max: 20,
                unit: "workers",
            },
            Field::RefreshMinutes => Kind::Number {
                min: 5,
                max: 240,
                unit: "minutes",
            },
            Field::WorkStart | Field::WorkEnd => Kind::Number {
                min: 0,
                max: 24,
                unit: ":00",
            },
            Field::SwitchAt => Kind::Number {
                min: 50,
                max: 99,
                unit: "% used",
            },
            Field::PollMinutes => Kind::Number {
                min: 1,
                max: 60,
                unit: "minutes",
            },
            Field::PhonePort => Kind::Number {
                min: 1024,
                max: 65535,
                unit: "port",
            },
            Field::WeekdaysOnly
            | Field::WorkerChrome
            | Field::AccountsEnabled
            | Field::AutoSwitch
            | Field::PhoneEnabled
            | Field::PhonePush => Kind::Toggle,
            Field::PhoneLogin => Kind::Line,
            Field::OpenIn
            | Field::ResumeAfterRestart
            | Field::TerminalColors
            | Field::TerminalSymbols
            | Field::GlobalAutonomy
            | Field::WorkerModel
            | Field::RefreshModel
            | Field::LightModel => Kind::Choice,
            Field::AboutMe
            | Field::SkillHints
            | Field::ExtraInstructions
            | Field::AutopilotAsks => Kind::LongText,
        }
    }

    fn path(self) -> &'static [&'static str] {
        match self {
            Field::MaxWorkers => &["max_workers"],
            Field::RefreshMinutes => &["refresh_minutes"],
            Field::WorkStart => &["work_hours", "start_hour"],
            Field::WorkEnd => &["work_hours", "end_hour"],
            Field::WeekdaysOnly => &["work_hours", "weekdays_only"],
            Field::OpenIn => &["open_in"],
            Field::WorkerChrome => &["worker_chrome"],
            Field::ResumeAfterRestart => &["resume_after_restart"],
            Field::TerminalColors => &["terminal", "colors"],
            Field::TerminalSymbols => &["terminal", "symbols"],
            Field::AboutMe => &["collector", "about_me"],
            Field::SkillHints => &["collector", "skill_hints"],
            Field::ExtraInstructions => &["collector", "extra_instructions"],
            Field::GlobalAutonomy => &["autonomy"],
            Field::AutopilotAsks => &["outward", "autopilot_asks"],
            Field::WorkerModel => &["worker_model"],
            Field::RefreshModel => &["collector", "model"],
            Field::LightModel => &["collector", "light_model"],
            Field::AccountsEnabled => &["accounts", "enabled"],
            Field::AutoSwitch => &["accounts", "auto_switch"],
            Field::SwitchAt => &["accounts", "switch_at"],
            Field::PollMinutes => &["accounts", "poll_minutes"],
            Field::PhoneEnabled => &["web", "enabled"],
            Field::PhonePort => &["web", "port"],
            Field::PhoneLogin => &["web", "allowed_login"],
            Field::PhonePush => &["web", "push"],
        }
    }

    fn is_model(self) -> bool {
        matches!(
            self,
            Field::WorkerModel | Field::RefreshModel | Field::LightModel
        )
    }

    fn model_id(self, app: &App) -> Option<String> {
        match self {
            Field::WorkerModel => app.cfg.worker_model.clone(),
            Field::RefreshModel => app.cfg.collector.model.clone(),
            Field::LightModel => app.cfg.collector.light_model.clone(),
            _ => None,
        }
    }

    fn number(self, app: &App) -> i64 {
        let cfg = &app.cfg;
        match self {
            Field::MaxWorkers => cfg.max_workers as i64,
            Field::RefreshMinutes => cfg.refresh_minutes as i64,
            Field::WorkStart => i64::from(cfg.work_hours.start_hour),
            Field::WorkEnd => i64::from(cfg.work_hours.end_hour),
            Field::SwitchAt => i64::from(cfg.accounts.switch_at),
            Field::PollMinutes => cfg.accounts.poll_minutes as i64,
            Field::PhonePort => i64::from(cfg.web.port),
            _ => 0,
        }
    }

    fn toggle(self, app: &App) -> bool {
        match self {
            Field::WeekdaysOnly => app.cfg.work_hours.weekdays_only,
            Field::WorkerChrome => app.cfg.worker_chrome,
            Field::AccountsEnabled => app.cfg.accounts.enabled,
            Field::AutoSwitch => app.cfg.accounts.auto_switch,
            Field::PhoneEnabled => app.cfg.web.enabled,
            Field::PhonePush => app.cfg.web.push,
            _ => false,
        }
    }

    fn long_text(self, app: &App) -> String {
        match self {
            Field::AboutMe => app.cfg.collector.about_me.clone(),
            Field::SkillHints => app.cfg.collector.skill_hints.clone(),
            Field::ExtraInstructions => app.cfg.collector.extra_instructions.clone(),
            Field::AutopilotAsks => app.cfg.outward.autopilot_asks.join("\n"),
            Field::PhoneLogin => app.cfg.web.allowed_login.clone(),
            _ => String::new(),
        }
    }

    fn choices(self, app: &App) -> Vec<Choice> {
        match self {
            Field::OpenIn => vec![
                Choice {
                    label: "In the board's window".into(),
                    stored: Some("board".into()),
                },
                Choice {
                    label: "In a new Ghostty window".into(),
                    stored: Some("new_window".into()),
                },
            ],
            Field::TerminalColors => COLOR_CHOICES
                .iter()
                .map(|(mode, label)| Choice {
                    label: (*label).into(),
                    stored: Some(mode.as_str().into()),
                })
                .collect(),
            Field::TerminalSymbols => SYMBOL_CHOICES
                .iter()
                .map(|(mode, label)| Choice {
                    label: (*label).into(),
                    stored: Some(mode.as_str().into()),
                })
                .collect(),
            Field::ResumeAfterRestart => RESUME_CHOICES
                .iter()
                .map(|(mode, label)| Choice {
                    label: (*label).into(),
                    stored: Some(mode.as_str().into()),
                })
                .collect(),
            Field::GlobalAutonomy => AUTONOMY_CHOICES
                .iter()
                .map(|a| Choice {
                    label: autonomy_label(*a).into(),
                    stored: Some(a.as_str().into()),
                })
                .collect(),
            field if field.is_model() => {
                let mut list: Vec<Choice> = MODELS
                    .iter()
                    .filter(|(_, id)| field != Field::LightModel || id.is_some())
                    .map(|(label, id)| Choice {
                        label: (*label).into(),
                        stored: id.map(str::to_string),
                    })
                    .collect();
                if let Some(custom) = field.model_id(app)
                    && !list
                        .iter()
                        .any(|c| c.stored.as_deref() == Some(custom.as_str()))
                {
                    list.push(Choice {
                        label: format!("Custom: {custom}"),
                        stored: Some(custom),
                    });
                }
                list
            }
            _ => Vec::new(),
        }
    }

    fn current_choice(self, app: &App) -> usize {
        let current = match self {
            Field::OpenIn => Some(
                match app.cfg.open_in {
                    OpenIn::Board => "board",
                    OpenIn::NewWindow => "new_window",
                }
                .to_string(),
            ),
            Field::GlobalAutonomy => Some(app.global_autonomy.as_str().to_string()),
            Field::ResumeAfterRestart => Some(app.cfg.resume_after_restart.as_str().to_string()),
            Field::TerminalColors => Some(app.cfg.terminal.colors.as_str().to_string()),
            Field::TerminalSymbols => Some(app.cfg.terminal.symbols.as_str().to_string()),
            field => field.model_id(app),
        };
        self.choices(app)
            .iter()
            .position(|c| c.stored == current)
            .unwrap_or(0)
    }
}

const COLOR_CHOICES: [(ColorMode, &str); 3] = [
    (ColorMode::Auto, "Auto"),
    (ColorMode::TrueColor, "Full colour"),
    (ColorMode::Palette256, "256 colours"),
];

const SYMBOL_CHOICES: [(SymbolMode, &str); 3] = [
    (SymbolMode::Auto, "Auto"),
    (SymbolMode::Rich, "Rich"),
    (SymbolMode::Plain, "Plain"),
];

const RESUME_CHOICES: [(ResumeAfterRestart, &str); 3] = [
    (ResumeAfterRestart::Ask, "Ask me"),
    (ResumeAfterRestart::Auto, "Resume by itself"),
    (ResumeAfterRestart::Off, "Leave them stopped"),
];

fn phone_help(app: &App) -> String {
    let web = &app.cfg.web;
    if web.host.trim().is_empty() {
        return "Run pushpak web setup in a terminal first. It saves this Mac's tailnet name and your Tailscale login, and prints the tailscale serve command.".into();
    }
    let state = match (&app.web, web.enabled) {
        (Some(_), _) => format!("Running now on 127.0.0.1:{}.", web.port),
        (None, true) => "Turned on; it starts when Pushpak starts again.".into(),
        (None, false) => "Off. Turning it on applies when Pushpak starts again.".into(),
    };
    format!(
        "{state} Open {} on the phone. Publish it on your tailnet once with: {}",
        crate::web::setup::url(&web.host),
        crate::web::setup::serve_command(web.port)
    )
}

fn autonomy_meaning(autonomy: Autonomy) -> &'static str {
    match autonomy {
        Autonomy::Ask => {
            "ASK FIRST: outward actions (posting, merging, pushing, Jira and Confluence changes) wait for your approval. Everything else runs on its own."
        }
        Autonomy::Autopilot => {
            "AUTOPILOT: workers drive everything themselves. Only the tools listed under \"Autopilot still asks\" wait for you."
        }
        Autonomy::Autonomous => {
            "AUTONOMOUS: nothing waits. Workers post, merge and push on their own. Use with care."
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectPart {
    Name,
    Folder,
    Base,
    Worktrees,
    Remove,
}

const PROJECT_PARTS: [ProjectPart; 5] = [
    ProjectPart::Name,
    ProjectPart::Folder,
    ProjectPart::Base,
    ProjectPart::Worktrees,
    ProjectPart::Remove,
];

impl ProjectPart {
    fn label(self) -> &'static str {
        match self {
            ProjectPart::Name => "GitHub repo",
            ProjectPart::Folder => "Local folder",
            ProjectPart::Base => "Base branch",
            ProjectPart::Worktrees => "Worktree folder",
            ProjectPart::Remove => "Remove",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ProjectPart::Folder => "path",
            ProjectPart::Base => "base",
            ProjectPart::Worktrees => "worktrees",
            ProjectPart::Name | ProjectPart::Remove => "",
        }
    }

    fn help(self) -> &'static str {
        match self {
            ProjectPart::Name => {
                "The owner/name on GitHub. The ranking run uses it to match PRs and issues to this folder."
            }
            ProjectPart::Folder => {
                "Your local clone. Review and reply cards for this repo run here."
            }
            ProjectPart::Base => "New code cards branch from origin/<base> after a fetch.",
            ProjectPart::Worktrees => {
                "Each code card gets its own git worktree in this folder, on a pushpak/<slug> branch, so workers never touch your main clone."
            }
            ProjectPart::Remove => {
                "Removes the project from Pushpak only. The folder, its worktrees and branches stay on disk."
            }
        }
    }
}

fn write_shown_projects(
    file: &std::path::Path,
    shown: &std::collections::BTreeMap<String, crate::config::RepoConfig>,
) -> Result<()> {
    if config_edit::has(file, &["repos"])? {
        return Ok(());
    }
    for (name, repo) in shown {
        let table = [
            ("path", Value::Text(repo.path.clone())),
            ("base", Value::Text(repo.base.clone())),
            ("worktrees", Value::Text(repo.worktrees.clone())),
        ];
        config_edit::set_table(file, &["repos", name], &table)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Setting(Field),
    Project(String),
    AddProject,
    ProjectPart(ProjectPart),
    Source(Source),
    SourcePart(SourcePart),
    Account(String),
    RefreshUsage,
    App(&'static str),
    Board(String),
    AddBoard,
    BoardPart(BoardPart),
    BoardRepo(String),
    BoardSource(Source),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Field(Field),
    NewProject,
    Part(ProjectPart),
    NewBoard,
    BoardPart(BoardPart),
}

struct Input {
    target: Target,
    buffer: String,
}

struct Status {
    text: String,
    ok: bool,
}

#[derive(Default)]
pub(super) struct SettingsScreen {
    section: usize,
    row: usize,
    input: Option<Input>,
    status: Option<Status>,
    open_project: Option<String>,
    open_source: Option<Source>,
    open_board: Option<String>,
    remove_armed: bool,
}

impl SettingsScreen {
    fn section(&self) -> Section {
        SECTIONS[self.section]
    }

    fn rows(&self, app: &App) -> Vec<Row> {
        match self.section() {
            Section::Accounts => return accounts_view::rows(app),
            Section::Apps => return accounts_view::app_rows(),
            Section::Boards => return boards_view::rows(app, self.open_board.as_deref()),
            _ => {}
        }
        if self.section() == Section::Sources {
            return match self.open_source {
                Some(source) => sources_view::parts(source)
                    .iter()
                    .map(|p| Row::SourcePart(*p))
                    .collect(),
                None => SOURCES.into_iter().map(Row::Source).collect(),
            };
        }
        match (self.section(), &self.open_project) {
            (Section::Projects, Some(_)) => {
                PROJECT_PARTS.iter().map(|p| Row::ProjectPart(*p)).collect()
            }
            (Section::Projects, None) => app
                .cfg
                .repos
                .keys()
                .cloned()
                .map(Row::Project)
                .chain([Row::AddProject])
                .collect(),
            (section, _) => section.fields().iter().map(|f| Row::Setting(*f)).collect(),
        }
    }

    fn row_at(&self, app: &App) -> Option<Row> {
        self.rows(app).get(self.row).cloned()
    }

    fn field(&self, app: &App) -> Option<Field> {
        match self.row_at(app) {
            Some(Row::Setting(field)) => Some(field),
            _ => None,
        }
    }

    pub(super) fn in_sources(&self) -> bool {
        self.section() == Section::Sources
    }

    pub(super) fn is_typing(&self) -> bool {
        self.input.is_some()
    }

    pub(super) fn handle_key(&mut self, app: &mut App, key: KeyEvent) -> Result<Action> {
        if self.input.is_some() {
            self.handle_typing(app, key);
            return Ok(Action::Nothing);
        }
        let keeps_remove_armed = key.code == KeyCode::Enter;
        if !keeps_remove_armed {
            self.remove_armed = false;
        }
        let rows = self.rows(app).len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(',') => self.back(app),
            KeyCode::Tab => self.jump_section(1),
            KeyCode::BackTab => self.jump_section(SECTIONS.len() - 1),
            KeyCode::Char(digit @ '1'..='9') => {
                self.section = digit as usize - '1' as usize;
                self.close_forms();
            }
            KeyCode::Char('t') if self.section() == Section::Sources => {
                if let Some(source) = self.current_source(app) {
                    app.check_source(source);
                }
            }
            KeyCode::Char('t') if self.section() == Section::Phone => self.send_test_push(app),
            KeyCode::Down | KeyCode::Char('j') if rows > 0 => self.row = (self.row + 1) % rows,
            KeyCode::Up | KeyCode::Char('k') if rows > 0 => self.row = (self.row + rows - 1) % rows,
            KeyCode::Right | KeyCode::Char('l') => self.change(app, 1),
            KeyCode::Left | KeyCode::Char('h') => self.change(app, -1),
            KeyCode::Char(' ') => self.change(app, 1),
            KeyCode::Enter => return Ok(self.edit(app)),
            _ => {}
        }
        Ok(Action::Nothing)
    }

    fn close_forms(&mut self) {
        self.row = 0;
        self.open_project = None;
        self.open_source = None;
        self.open_board = None;
    }

    fn current_source(&self, app: &App) -> Option<Source> {
        match (self.open_source, self.row_at(app)) {
            (Some(source), _) | (None, Some(Row::Source(source))) => Some(source),
            _ => None,
        }
    }

    fn back(&mut self, app: &mut App) {
        if self.close_board(app) {
            return;
        }
        if let Some(source) = self.open_source.take() {
            self.row = SOURCES.iter().position(|s| *s == source).unwrap_or(0);
            return;
        }
        match self.open_project.take() {
            Some(name) => {
                self.row = app.cfg.repos.keys().position(|k| *k == name).unwrap_or(0);
            }
            None => app.view = View::Board,
        }
    }

    fn jump_section(&mut self, by: usize) {
        self.section = (self.section + by) % SECTIONS.len();
        self.close_forms();
    }

    fn change(&mut self, app: &mut App, step: i64) {
        if self.section() == Section::Boards {
            if let Some(row) = self.row_at(app) {
                self.change_board(app, &row, step);
            }
            return;
        }
        match (self.open_source, self.row_at(app)) {
            (_, Some(Row::Source(source))) => return self.toggle_source(app, source),
            (Some(source), Some(Row::SourcePart(part))) => {
                return self.change_source(app, source, part, step);
            }
            _ => {}
        }
        let Some(field) = self.field(app) else {
            return;
        };
        match field.kind() {
            Kind::Number { min, max, .. } => {
                let next = (field.number(app) + step).clamp(min, max);
                self.save(app, field.path(), Some(Value::Int(next)));
            }
            Kind::Toggle => {
                let flipped = !field.toggle(app);
                let saved = self.save(app, field.path(), Some(Value::Bool(flipped)));
                if saved && field == Field::AccountsEnabled {
                    app.forget_app_state(crate::apps::ExternalApp::key(&crate::apps::CLAUDE_SWAP));
                }
            }
            Kind::Choice => {
                let choices = field.choices(app);
                let count = choices.len() as i64;
                let at = (field.current_choice(app) as i64 + step).rem_euclid(count) as usize;
                self.pick(app, field, choices[at].stored.clone());
            }
            Kind::LongText | Kind::Line => {}
        }
    }

    fn send_test_push(&mut self, app: &mut App) {
        match app.test_push() {
            Ok(Ok(message)) => {
                self.status = None;
                app.say(message);
            }
            Ok(Err(message)) => self.fail(message),
            Err(err) => self.fail(format!("{err:#}")),
        }
    }

    pub(super) fn in_phone(&self) -> bool {
        self.section() == Section::Phone
    }

    fn pick(&mut self, app: &mut App, field: Field, stored: Option<String>) {
        if field == Field::GlobalAutonomy {
            let chosen = stored.as_deref().and_then(Autonomy::parse);
            if let Some(autonomy) = chosen
                && let Err(err) = app.set_global_autonomy(autonomy)
            {
                self.fail(format!("{err:#}"));
                return;
            }
        }
        self.save(app, field.path(), stored.map(Value::Text));
    }

    fn type_into(&mut self, target: Target, buffer: String) {
        self.input = Some(Input { target, buffer });
    }

    fn edit(&mut self, app: &mut App) -> Action {
        let Some(row) = self.row_at(app) else {
            return Action::Nothing;
        };
        if self.section() == Section::Boards {
            return self.edit_board(app, row);
        }
        match row {
            Row::Setting(field) => return self.edit_field(app, field),
            Row::Project(name) => {
                self.open_project = Some(name);
                self.row = 0;
            }
            Row::AddProject => self.type_into(Target::NewProject, "~/".into()),
            Row::Source(source) => {
                self.open_source = Some(source);
                self.row = 0;
            }
            Row::SourcePart(part) => {
                if let Some(source) = self.open_source {
                    return self.activate_source_part(app, source, part);
                }
            }
            Row::Account(email) => self.make_active(app, &email),
            Row::RefreshUsage => app.poll_accounts(),
            Row::App(key) => return self.install_app(app, key),
            Row::ProjectPart(ProjectPart::Remove) => self.remove_project(app),
            Row::ProjectPart(part) => {
                let current = self.project_value(app, part);
                self.type_into(Target::Part(part), current);
            }
            Row::Board(_)
            | Row::AddBoard
            | Row::BoardPart(_)
            | Row::BoardRepo(_)
            | Row::BoardSource(_) => {}
        }
        Action::Nothing
    }

    fn edit_field(&mut self, app: &mut App, field: Field) -> Action {
        match field.kind() {
            Kind::LongText => return Action::EditSetting(field),
            Kind::Line => self.type_into(Target::Field(field), field.long_text(app)),
            Kind::Number { .. } => {
                self.type_into(Target::Field(field), field.number(app).to_string())
            }
            Kind::Choice if field.is_model() => self.type_into(
                Target::Field(field),
                field.model_id(app).unwrap_or_default(),
            ),
            Kind::Choice | Kind::Toggle => self.change(app, 1),
        }
        Action::Nothing
    }

    fn handle_typing(&mut self, app: &mut App, key: KeyEvent) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.input = None,
            KeyCode::Backspace => {
                input.buffer.pop();
            }
            KeyCode::Char(c) => input.buffer.push(c),
            KeyCode::Enter => {
                if let Some(input) = self.input.take() {
                    self.commit(app, input);
                }
            }
            _ => {}
        }
    }

    fn commit(&mut self, app: &mut App, input: Input) {
        let typed = input.buffer.trim().to_string();
        match input.target {
            Target::Field(field) => self.commit_field(app, field, typed),
            Target::NewProject => self.add_project(app, &typed),
            Target::Part(part) => self.commit_part(app, part, typed),
            Target::NewBoard => self.add_board(app, &typed),
            Target::BoardPart(part) => self.commit_board_part(app, part, typed),
        }
    }

    fn commit_field(&mut self, app: &mut App, field: Field, typed: String) {
        match field.kind() {
            Kind::Number { min, max, unit } => match typed.parse::<i64>() {
                Ok(n) if (min..=max).contains(&n) => {
                    self.save(app, field.path(), Some(Value::Int(n)));
                }
                _ => self.fail(format!("Type a whole number from {min} to {max} ({unit}).")),
            },
            _ if typed.is_empty() && field == Field::LightModel => {
                self.fail("Light tasks need a model. Pick one with ←→ or type a model id.".into())
            }
            _ if typed.is_empty() => {
                self.save(app, field.path(), None);
            }
            _ => {
                self.save(app, field.path(), Some(Value::Text(typed)));
            }
        }
    }

    fn project_value(&self, app: &App, part: ProjectPart) -> String {
        let Some(name) = &self.open_project else {
            return String::new();
        };
        let Some(repo) = app.cfg.repos.get(name) else {
            return String::new();
        };
        match part {
            ProjectPart::Name => name.clone(),
            ProjectPart::Folder => repo.path.clone(),
            ProjectPart::Base => repo.base.clone(),
            ProjectPart::Worktrees => repo.worktrees.clone(),
            ProjectPart::Remove => String::new(),
        }
    }

    fn add_project(&mut self, app: &mut App, typed: &str) {
        let found = match projects::detect(typed) {
            Ok(found) => found,
            Err(err) => return self.fail(format!("{err:#}")),
        };
        if app.cfg.repos.contains_key(&found.name) {
            return self.fail(format!("{} is already a project.", found.name));
        }
        let table = [
            ("path", Value::Text(found.path.clone())),
            ("base", Value::Text(found.base.clone())),
            ("worktrees", Value::Text(found.worktrees.clone())),
        ];
        let shown = app.cfg.repos.clone();
        let added = self.save_with(app, |file| {
            write_shown_projects(file, &shown)?;
            config_edit::set_table(file, &["repos", &found.name], &table)
        });
        if added {
            self.status = Some(Status {
                text: format!("added {} ✓", found.name),
                ok: true,
            });
            self.open_project = Some(found.name);
            self.row = 0;
        }
    }

    fn commit_part(&mut self, app: &mut App, part: ProjectPart, typed: String) {
        let Some(name) = self.open_project.clone() else {
            return;
        };
        if typed.is_empty() {
            return self.fail(format!("{} cannot be empty.", part.label()));
        }
        let shown = app.cfg.repos.clone();
        if part != ProjectPart::Name {
            self.save_with(app, |file| {
                write_shown_projects(file, &shown)?;
                config_edit::set(file, &["repos", &name, part.key()], Value::Text(typed))
            });
            return;
        }
        if typed == name {
            return;
        }
        if projects::github_name(&format!("https://github.com/{typed}")).is_none() {
            return self.fail("Type the GitHub repo as owner/name.".into());
        }
        if app.cfg.repos.contains_key(&typed) {
            return self.fail(format!("{typed} is already a project."));
        }
        let Some(repo) = app.cfg.repos.get(&name).cloned() else {
            return;
        };
        let table = [
            ("path", Value::Text(repo.path)),
            ("base", Value::Text(repo.base)),
            ("worktrees", Value::Text(repo.worktrees)),
        ];
        let renamed = self.save_with(app, |file| {
            write_shown_projects(file, &shown)?;
            config_edit::set_table(file, &["repos", &typed], &table)?;
            config_edit::remove(file, &["repos", &name])
        });
        if renamed {
            self.open_project = Some(typed);
        }
    }

    fn remove_project(&mut self, app: &mut App) {
        let Some(name) = self.open_project.clone() else {
            return;
        };
        if !self.remove_armed {
            self.remove_armed = true;
            return;
        }
        self.remove_armed = false;
        let shown = app.cfg.repos.clone();
        let removed = self.save_with(app, |file| {
            write_shown_projects(file, &shown)?;
            config_edit::remove(file, &["repos", &name])
        });
        if removed {
            self.status = Some(Status {
                text: format!("removed {name} ✓"),
                ok: true,
            });
            self.open_project = None;
            self.row = 0;
        }
    }

    pub(super) fn long_text(&self, app: &App, field: Field) -> String {
        field.long_text(app)
    }

    pub(super) fn save_long_text(&mut self, app: &mut App, field: Field, edited: &str) {
        let value = match field {
            Field::AutopilotAsks => Value::List(
                edited
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect(),
            ),
            _ => Value::Text(edited.trim().to_string()),
        };
        self.save(app, field.path(), Some(value));
    }

    fn save(&mut self, app: &mut App, path: &[&str], value: Option<Value>) -> bool {
        self.save_with(app, |file| match value {
            Some(value) => config_edit::set(file, path, value),
            None => config_edit::remove(file, path),
        })
    }

    fn save_with(
        &mut self,
        app: &mut App,
        write: impl FnOnce(&std::path::Path) -> Result<crate::config::Config>,
    ) -> bool {
        let file = app.paths.config_file.clone();
        match write(&file) {
            Ok(cfg) => {
                app.apply_config(cfg);
                self.status = Some(Status {
                    text: format!("saved {} ✓", Local::now().format("%H:%M")),
                    ok: true,
                });
                true
            }
            Err(err) => {
                self.fail(format!("Not saved: {err:#}"));
                false
            }
        }
    }

    fn fail(&mut self, text: String) {
        self.status = Some(Status { text, ok: false });
    }

    pub(super) fn draw(&self, frame: &mut Frame, app: &App, area: Rect) {
        let [sidebar, detail] =
            Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(30)])
                .spacing(1)
                .areas(area);
        self.draw_sidebar(frame, app, sidebar);
        self.draw_detail(frame, app, detail);
    }

    fn draw_sidebar(&self, frame: &mut Frame, app: &App, area: Rect) {
        let items: Vec<ListItem> = SECTIONS
            .iter()
            .enumerate()
            .map(|(index, section)| {
                let selected = index == self.section;
                let name_style = if selected {
                    Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(palette::DIM)
                };
                let mut line = vec![
                    Span::styled(
                        format!("{} ", section.icon()),
                        Style::new().fg(section.accent()),
                    ),
                    Span::styled(section.title(), name_style),
                ];
                if *section == Section::Accounts && app.accounts_ready() {
                    line.push(dim(format!("  {}", app.accounts.accounts.len())));
                }
                if *section == Section::Projects {
                    line.push(dim(format!("  {}", app.cfg.repos.len())));
                }
                if *section == Section::Sources {
                    let on = SOURCES.iter().filter(|s| s.enabled(&app.cfg)).count();
                    line.push(dim(format!("  {on}")));
                    if sources_view::has_problem(app) {
                        line.push(Span::styled(" !", Style::new().fg(palette::RED)));
                    }
                }
                ListItem::new(vec![Line::from(line), Line::default()])
            })
            .collect();
        let mut state = ListState::default().with_selected(Some(self.section));
        let list = List::new(items)
            .block(panel("Settings", palette::BLUE))
            .highlight_symbol(Line::from(Span::styled(
                "▌ ",
                Style::new().fg(self.section().accent()),
            )))
            .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
            .highlight_style(Style::new().bg(palette::CARD_SELECTED));
        frame.render_stateful_widget(list, area, &mut state);
    }

    fn draw_detail(&self, frame: &mut Frame, app: &App, area: Rect) {
        let section = self.section();
        let accent = section.accent();
        let title = match (&self.open_project, self.open_source) {
            _ if section == Section::Boards => self
                .board_title(app)
                .unwrap_or_else(|| section.title().to_string()),
            (Some(name), _) if section == Section::Projects => format!("Projects › {name}"),
            (_, Some(source)) if section == Section::Sources => {
                format!("Sources › {}", source.title())
            }
            _ => section.title().to_string(),
        };
        let mut block = panel(&title, accent);
        if let Some(status) = self.status.as_ref().filter(|s| s.ok) {
            block = block.title_top(
                Line::from(Span::styled(
                    format!(" {} ", status.text),
                    Style::new().fg(palette::GREEN),
                ))
                .right_aligned(),
            );
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let [rows_area, help_area] =
            Layout::vertical([Constraint::Min(3), Constraint::Length(HELP_HEIGHT)]).areas(inner);

        let rows = self.rows(app);
        if rows.is_empty() {
            frame.render_widget(
                Paragraph::new(vec![
                    Line::default(),
                    Line::from(dim(format!(
                        "{} arrive in the next update.",
                        section.title()
                    ))),
                ]),
                rows_area,
            );
            return;
        }
        let spaced = rows.len() * 2 <= rows_area.height as usize;
        let items: Vec<ListItem> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let selected = index == self.row;
                let mut lines = vec![self.row_line(app, row, selected, accent)];
                if spaced {
                    lines.push(Line::default());
                }
                ListItem::new(lines)
            })
            .collect();
        let mut state = ListState::default().with_selected(Some(self.row));
        let list = List::new(items)
            .highlight_symbol(Line::from(Span::styled("▌ ", Style::new().fg(accent))))
            .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
            .highlight_style(Style::new().bg(palette::CARD_SELECTED));
        frame.render_stateful_widget(list, rows_area, &mut state);
        if let Some(row) = self.row_at(app) {
            frame.render_widget(self.help(app, &row, help_area.width), help_area);
        }
    }

    fn label(text: &str, selected: bool) -> Span<'static> {
        let style = if selected {
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(palette::DIM)
        };
        Span::styled(
            format!("{:<LABEL_WIDTH$}", one_line(text, LABEL_WIDTH - 2)),
            style,
        )
    }

    fn typing_span(&self, target: Target) -> Option<Span<'static>> {
        self.input
            .as_ref()
            .filter(|i| i.target == target)
            .map(|input| {
                Span::styled(
                    format!(" {}▏", input.buffer),
                    Style::new().fg(palette::TEXT).bg(palette::FAINT),
                )
            })
    }

    fn row_line(&self, app: &App, row: &Row, selected: bool, accent: Color) -> Line<'static> {
        match row {
            Row::Setting(field) => {
                let mut spans = vec![Self::label(field.label(), selected)];
                spans.extend(self.value_spans(app, *field, selected, accent));
                Line::from(spans)
            }
            Row::Source(source) => sources_view::list_line(app, *source, selected),
            Row::Board(_)
            | Row::AddBoard
            | Row::BoardPart(_)
            | Row::BoardRepo(_)
            | Row::BoardSource(_) => self.board_line(app, row, selected),
            Row::Account(email) => accounts_view::account_line(app, email, selected),
            Row::RefreshUsage => accounts_view::refresh_line(app, selected),
            Row::App(key) => accounts_view::app_line(app, key, selected),
            Row::SourcePart(part) => {
                let mut spans = vec![Self::label(part.label(), selected)];
                if let Some(source) = self.open_source {
                    spans.extend(self.part_spans(app, source, *part));
                }
                Line::from(spans)
            }
            Row::Project(name) => {
                let repo = &app.cfg.repos[name];
                Line::from(vec![
                    Self::label(name, selected),
                    Span::styled(
                        format!("⎇ {:<BRANCH_WIDTH$}", repo.base),
                        Style::new().fg(palette::CYAN),
                    ),
                    Span::styled(repo.path.clone(), Style::new().fg(palette::TEXT)),
                ])
            }
            Row::AddProject => {
                let value = self
                    .typing_span(Target::NewProject)
                    .unwrap_or_else(|| dim("type a local folder; the rest is filled in"));
                Line::from(vec![
                    Span::styled(
                        format!("{:<LABEL_WIDTH$}", "+ Add project"),
                        Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
                    ),
                    value,
                ])
            }
            Row::ProjectPart(ProjectPart::Remove) => {
                let value = if self.remove_armed {
                    pill("Press Enter again to remove", palette::RED)
                } else {
                    Span::styled("Remove from Pushpak", Style::new().fg(palette::RED))
                };
                Line::from(vec![
                    Self::label(ProjectPart::Remove.label(), selected),
                    value,
                ])
            }
            Row::ProjectPart(part) => {
                let value = self.typing_span(Target::Part(*part)).unwrap_or_else(|| {
                    Span::styled(
                        self.project_value(app, *part),
                        Style::new().fg(palette::TEXT),
                    )
                });
                Line::from(vec![Self::label(part.label(), selected), value])
            }
        }
    }

    fn value_spans(
        &self,
        app: &App,
        field: Field,
        selected: bool,
        accent: Color,
    ) -> Vec<Span<'static>> {
        if let Some(typing) = self.typing_span(Target::Field(field)) {
            return vec![typing];
        }
        match field.kind() {
            Kind::Number { unit, .. } => {
                let number = field.number(app);
                let shown = if unit == ":00" {
                    format!("{number:02}:00")
                } else {
                    number.to_string()
                };
                let unit_text = if unit == ":00" {
                    String::new()
                } else {
                    format!(" {unit}")
                };
                if selected {
                    vec![
                        Span::styled("‹ ", Style::new().fg(accent)),
                        Span::styled(
                            shown,
                            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(" ›", Style::new().fg(accent)),
                        dim(unit_text),
                    ]
                } else {
                    vec![
                        Span::styled(shown, Style::new().fg(palette::TEXT)),
                        dim(unit_text),
                    ]
                }
            }
            Kind::Toggle => {
                if field.toggle(app) {
                    vec![Span::styled(
                        "● on",
                        Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
                    )]
                } else {
                    vec![dim("○ off")]
                }
            }
            Kind::Choice if field == Field::GlobalAutonomy => {
                let mut spans = Vec::new();
                for autonomy in AUTONOMY_CHOICES {
                    if autonomy == app.global_autonomy {
                        spans.push(pill(autonomy_label(autonomy), autonomy_color(autonomy)));
                    } else {
                        spans.push(dim(format!(" {} ", autonomy_label(autonomy))));
                    }
                    spans.push(Span::raw(" "));
                }
                spans
            }
            Kind::Choice => {
                let choices = field.choices(app);
                let label = choices
                    .get(field.current_choice(app))
                    .map(|c| c.label.clone())
                    .unwrap_or_default();
                if selected {
                    vec![
                        Span::styled("‹ ", Style::new().fg(accent)),
                        pill(label, accent),
                        Span::styled(" ›", Style::new().fg(accent)),
                    ]
                } else {
                    vec![Span::styled(label, Style::new().fg(palette::TEXT))]
                }
            }
            Kind::Line => {
                let text = field.long_text(app);
                if text.trim().is_empty() {
                    vec![dim("not set")]
                } else {
                    vec![Span::styled(text, Style::new().fg(palette::TEXT))]
                }
            }
            Kind::LongText => {
                let text = field.long_text(app);
                if text.trim().is_empty() {
                    vec![dim("not set")]
                } else {
                    let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
                    let more = if lines > 1 {
                        format!("  +{} lines", lines - 1)
                    } else {
                        String::new()
                    };
                    vec![
                        Span::styled(
                            one_line(&text, LONG_TEXT_PREVIEW),
                            Style::new().fg(palette::TEXT),
                        ),
                        dim(more),
                    ]
                }
            }
        }
    }

    fn help(&self, app: &App, row: &Row, width: u16) -> Paragraph<'static> {
        let (about, how) = match row {
            Row::Setting(field) => (field.help(app), Self::how(self.input.is_some(), *field)),
            Row::Board(_)
            | Row::AddBoard
            | Row::BoardPart(_)
            | Row::BoardRepo(_)
            | Row::BoardSource(_) => self.board_help(app, row),
            Row::Source(source) => Self::source_help(app, *source),
            Row::Account(email) => accounts_view::account_help(app, email),
            Row::RefreshUsage => accounts_view::refresh_help(app),
            Row::App(key) => accounts_view::app_help(app, key),
            Row::SourcePart(part) => match self.open_source {
                Some(source) => self.part_help(app, source, *part),
                None => (String::new(), ""),
            },
            Row::Project(name) => (
                format!("{name}. Code cards for this repo get their own worktree and branch; other cards run in its folder."),
                "Enter to open and edit",
            ),
            Row::AddProject if self.input.is_some() => (
                "Type the folder of a local clone. Pushpak reads its GitHub name from origin, its base branch from origin/HEAD, and puts worktrees in a .wt folder beside it.".into(),
                "Enter to add · Esc to cancel",
            ),
            Row::AddProject => (
                "Add a repo you work in. Pushpak fills in the details from git, and you can change them after.".into(),
                "Enter to type a folder",
            ),
            Row::ProjectPart(ProjectPart::Remove) => (
                ProjectPart::Remove.help().into(),
                "Enter twice to remove · Esc to go back",
            ),
            Row::ProjectPart(part) if self.input.is_some() => (part.help().into(), "Enter to save · Esc to cancel"),
            Row::ProjectPart(part) => (part.help().into(), "Enter to edit · Esc back to projects"),
        };
        let mut lines = vec![
            Line::from(Span::styled(
                "─".repeat(width as usize),
                Style::new().fg(palette::FAINT),
            )),
            Line::from(Span::styled(about, Style::new().fg(palette::TEXT))),
            Line::from(dim(how)),
        ];
        if let Some(status) = self.status.as_ref().filter(|s| !s.ok) {
            lines.push(Line::from(Span::styled(
                format!("✕ {}", status.text),
                Style::new().fg(palette::RED),
            )));
        }
        Paragraph::new(lines).wrap(Wrap { trim: true })
    }

    fn how(typing: bool, field: Field) -> &'static str {
        match (typing, field.kind()) {
            (true, _) => {
                "Type, then Enter to save · Esc to cancel · an empty model id means the default"
            }
            (false, Kind::Number { .. }) => "←→ to change · Enter to type a value · saves at once",
            (false, Kind::Toggle) => "←→ or Enter to switch · saves at once",
            (false, Kind::Choice) if field.is_model() => {
                "←→ to pick · Enter to type any model id · saves at once"
            }
            (false, Kind::Choice) => "←→ to pick · saves at once",
            (false, Kind::LongText) => "Enter to edit in your $EDITOR · saves when you close it",
            (false, Kind::Line) => "Enter to type · saves at once",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::app;
    use crate::boards::MAIN_BOARD;
    use crate::model::CardState;
    use crate::sources::Health;
    use crossterm::event::KeyModifiers;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn press(screen: &mut SettingsScreen, app: &mut App, code: KeyCode) -> Action {
        screen
            .handle_key(app, KeyEvent::new(code, KeyModifiers::NONE))
            .unwrap()
    }

    fn type_text(screen: &mut SettingsScreen, app: &mut App, text: &str) {
        for c in text.chars() {
            press(screen, app, KeyCode::Char(c));
        }
    }

    fn render(screen: &SettingsScreen, app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        terminal
            .draw(|frame| screen.draw(frame, app, frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn saved_file(app: &App) -> String {
        std::fs::read_to_string(&app.paths.config_file).unwrap_or_default()
    }

    #[test]
    fn every_section_draws_its_title_and_rows() {
        let app = app();
        let mut screen = SettingsScreen::default();
        for (index, section) in SECTIONS.iter().enumerate() {
            screen.section = index;
            let shown = render(&screen, &app);
            assert!(shown.contains(section.title()));
            for field in section.fields() {
                assert!(shown.contains(field.label()), "{:?}", field);
            }
        }
        screen.section = 2;
        println!("{}", render(&screen, &app));
    }

    #[test]
    fn the_phone_section_turns_the_app_on_and_saves_the_login() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        to_section(&mut screen, &mut app, Section::Phone);
        assert!(render(&screen, &app).contains("pushpak web setup"));
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(app.cfg.web.enabled);
        assert!(saved_file(&app).contains("[web]"));
        press(&mut screen, &mut app, KeyCode::Down);
        press(&mut screen, &mut app, KeyCode::Down);
        press(&mut screen, &mut app, KeyCode::Enter);
        type_text(&mut screen, &mut app, "dex@example.com");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.cfg.web.allowed_login, "dex@example.com");
        assert!(saved_file(&app).contains("allowed_login = \"dex@example.com\""));
        press(&mut screen, &mut app, KeyCode::Char('t'));
        assert!(render(&screen, &app).contains("Notifications are off"));
    }

    #[test]
    fn the_phone_help_shows_the_address_and_serve_command_once_set_up() {
        let mut app = app();
        app.cfg.web.host = "mac.tail.ts.net".into();
        let help = phone_help(&app);
        assert!(help.contains("https://mac.tail.ts.net/"));
        assert!(help.contains("tailscale serve --bg --https=443 http://127.0.0.1:7878"));
    }

    #[test]
    fn arrows_pick_a_worker_model_and_save_it() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Char('3'));
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.cfg.worker_model.as_deref(), Some("claude-opus-5-5"));
        assert!(saved_file(&app).contains("worker_model = \"claude-opus-5-5\""));
        press(&mut screen, &mut app, KeyCode::Left);
        assert_eq!(app.cfg.worker_model, None);
        assert!(!saved_file(&app).contains("worker_model"));
    }

    #[test]
    fn a_custom_model_id_can_be_typed() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Char('3'));
        press(&mut screen, &mut app, KeyCode::Down);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(screen.is_typing());
        type_text(&mut screen, &mut app, "claude-opus-5-5[1m]");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!screen.is_typing());
        assert_eq!(
            app.cfg.collector.model.as_deref(),
            Some("claude-opus-5-5[1m]")
        );
        assert!(render(&screen, &app).contains("Custom: claude-opus-5-5[1m]"));
    }

    #[test]
    fn the_light_model_never_falls_back_to_nothing() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Char('3'));
        screen.row = 2;
        for _ in 0..6 {
            press(&mut screen, &mut app, KeyCode::Right);
            assert!(app.cfg.collector.light_model.is_some());
        }
        press(&mut screen, &mut app, KeyCode::Enter);
        while screen.input.as_ref().is_some_and(|i| !i.buffer.is_empty()) {
            press(&mut screen, &mut app, KeyCode::Backspace);
        }
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(app.cfg.collector.light_model.is_some());
        assert!(render(&screen, &app).contains("Light tasks need a model"));
    }

    #[test]
    fn numbers_step_within_their_range_and_typed_values_are_checked() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Left);
        assert_eq!(app.cfg.max_workers, 4);
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Backspace);
        type_text(&mut screen, &mut app, "99");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.cfg.max_workers, 4);
        assert!(render(&screen, &app).contains("from 1 to 20"));
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Backspace);
        press(&mut screen, &mut app, KeyCode::Backspace);
        type_text(&mut screen, &mut app, "7");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.cfg.max_workers, 7);
    }

    #[test]
    fn autonomy_changes_the_live_mode_and_the_file() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Char('2'));
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.global_autonomy, Autonomy::Autopilot);
        assert!(saved_file(&app).contains("autonomy = \"autopilot\""));
        assert!(render(&screen, &app).contains("AUTOPILOT: workers drive everything"));
    }

    #[test]
    fn long_text_goes_to_the_editor_and_lists_split_by_line() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        press(&mut screen, &mut app, KeyCode::Char('2'));
        press(&mut screen, &mut app, KeyCode::Down);
        let action = press(&mut screen, &mut app, KeyCode::Enter);
        assert!(matches!(action, Action::EditSetting(Field::AutopilotAsks)));
        screen.save_long_text(
            &mut app,
            Field::AutopilotAsks,
            "Bash(git push:*)\n\n  mcp__x__send  \n",
        );
        assert_eq!(
            app.cfg.outward.autopilot_asks,
            vec!["Bash(git push:*)".to_string(), "mcp__x__send".to_string()]
        );
    }

    #[test]
    fn toggles_flip_and_esc_goes_back_to_the_board() {
        let mut app = app();
        app.view = View::Settings;
        let mut screen = SettingsScreen {
            row: 4,
            ..Default::default()
        };
        let before = app.cfg.work_hours.weekdays_only;
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.cfg.work_hours.weekdays_only, !before);
        press(&mut screen, &mut app, KeyCode::Esc);
        assert_eq!(app.view, View::Board);
    }

    #[test]
    fn chrome_toggle_turns_off_and_saves() {
        let mut app = app();
        app.view = View::Settings;
        let mut screen = SettingsScreen {
            row: 6,
            ..Default::default()
        };
        assert!(app.cfg.worker_chrome);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!app.cfg.worker_chrome);
        assert!(saved_file(&app).contains("worker_chrome = false"));
    }

    #[test]
    fn after_restart_choice_steps_from_ask_to_resume_and_saves() {
        let mut app = app();
        app.view = View::Settings;
        let mut screen = SettingsScreen {
            row: 7,
            ..Default::default()
        };
        assert_eq!(app.cfg.resume_after_restart, ResumeAfterRestart::Ask);
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.cfg.resume_after_restart, ResumeAfterRestart::Auto);
        assert!(saved_file(&app).contains("resume_after_restart = \"auto\""));
    }

    fn git_repo(remote: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for args in [vec!["init", "-q"], vec!["remote", "add", "origin", remote]] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(&args)
                .status()
                .unwrap()
                .success();
            assert!(ok);
        }
        dir
    }

    fn add_project(screen: &mut SettingsScreen, app: &mut App, folder: &std::path::Path) {
        press(screen, app, KeyCode::Char('4'));
        let add_row = screen.rows(app).len() - 1;
        screen.row = add_row;
        press(screen, app, KeyCode::Enter);
        assert!(screen.is_typing());
        for _ in 0..2 {
            press(screen, app, KeyCode::Backspace);
        }
        type_text(screen, app, &folder.to_string_lossy());
        press(screen, app, KeyCode::Enter);
    }

    #[test]
    fn a_folder_becomes_a_project_with_details_from_git() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        let added = &app.cfg.repos["me/demo"];
        assert_eq!(added.base, "main");
        assert!(added.worktrees.ends_with(".wt"));
        assert!(saved_file(&app).contains("[repos.\"me/demo\"]"));
        assert_eq!(screen.open_project.as_deref(), Some("me/demo"));
        let shown = render(&screen, &app);
        assert!(shown.contains("Projects › me/demo"));
        assert!(shown.contains("Worktree folder"));
    }

    #[test]
    fn a_folder_that_is_not_a_repo_is_not_added() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let before = app.cfg.repos.len();
        let plain = tempfile::tempdir().unwrap();
        add_project(&mut screen, &mut app, plain.path());
        assert_eq!(app.cfg.repos.len(), before);
        let status = screen.status.as_ref().unwrap();
        assert!(!status.ok);
        assert!(status.text.ends_with("is not inside a git repo."));
        assert!(render(&screen, &app).contains("✕"));
    }

    #[test]
    fn the_same_repo_cannot_be_added_twice() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("https://github.com/me/twice.git");
        add_project(&mut screen, &mut app, repo.path());
        press(&mut screen, &mut app, KeyCode::Esc);
        add_project(&mut screen, &mut app, repo.path());
        assert!(render(&screen, &app).contains("me/twice is already a project"));
    }

    #[test]
    fn project_parts_can_be_edited_and_renamed() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        screen.row = 2;
        press(&mut screen, &mut app, KeyCode::Enter);
        for _ in 0.."main".len() {
            press(&mut screen, &mut app, KeyCode::Backspace);
        }
        type_text(&mut screen, &mut app, "develop");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.cfg.repos["me/demo"].base, "develop");

        screen.row = 0;
        press(&mut screen, &mut app, KeyCode::Enter);
        for _ in 0.."demo".len() {
            press(&mut screen, &mut app, KeyCode::Backspace);
        }
        type_text(&mut screen, &mut app, "renamed");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!app.cfg.repos.contains_key("me/demo"));
        assert_eq!(app.cfg.repos["me/renamed"].base, "develop");
        assert_eq!(screen.open_project.as_deref(), Some("me/renamed"));
    }

    #[test]
    fn an_empty_project_part_is_refused() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        screen.row = 1;
        press(&mut screen, &mut app, KeyCode::Enter);
        while screen.input.as_ref().is_some_and(|i| !i.buffer.is_empty()) {
            press(&mut screen, &mut app, KeyCode::Backspace);
        }
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(render(&screen, &app).contains("Local folder cannot be empty"));
        assert!(!app.cfg.repos["me/demo"].path.is_empty());
    }

    #[test]
    fn remove_needs_a_second_enter_and_leaves_the_folder() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        screen.row = PROJECT_PARTS.len() - 1;
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(app.cfg.repos.contains_key("me/demo"));
        assert!(render(&screen, &app).contains("Press Enter again to remove"));
        press(&mut screen, &mut app, KeyCode::Down);
        press(&mut screen, &mut app, KeyCode::Up);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(app.cfg.repos.contains_key("me/demo"));
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!app.cfg.repos.contains_key("me/demo"));
        assert_eq!(screen.open_project, None);
        assert!(repo.path().is_dir());
    }

    #[test]
    fn esc_closes_the_project_form_before_leaving_settings() {
        let mut app = app();
        app.view = View::Settings;
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        press(&mut screen, &mut app, KeyCode::Esc);
        assert_eq!(screen.open_project, None);
        assert_eq!(app.view, View::Settings);
        assert_eq!(screen.row_at(&app), Some(Row::Project("me/demo".into())));
        press(&mut screen, &mut app, KeyCode::Esc);
        assert_eq!(app.view, View::Board);
    }

    #[test]
    fn the_built_in_project_is_kept_when_the_first_project_is_added() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let built_in: Vec<String> = app.cfg.repos.keys().cloned().collect();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        for name in &built_in {
            assert!(app.cfg.repos.contains_key(name), "{name}");
        }
        assert_eq!(app.cfg.repos.len(), built_in.len() + 1);
    }

    #[test]
    fn a_saved_project_can_be_removed() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        let repo = git_repo("git@github.com:me/demo.git");
        add_project(&mut screen, &mut app, repo.path());
        let mut screen = SettingsScreen::default();
        let first = app
            .cfg
            .repos
            .keys()
            .next()
            .cloned()
            .expect("a saved project");
        press(&mut screen, &mut app, KeyCode::Char('4'));
        press(&mut screen, &mut app, KeyCode::Enter);
        screen.row = PROJECT_PARTS.len() - 1;
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!app.cfg.repos.contains_key(&first));
    }

    fn open_sources(screen: &mut SettingsScreen, app: &mut App) {
        to_section(screen, app, Section::Sources);
    }

    fn row_of(source: Source) -> usize {
        SOURCES.iter().position(|s| *s == source).unwrap()
    }

    #[test]
    fn the_sources_list_shows_every_source_and_its_reader() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        let shown = render(&screen, &app);
        for source in SOURCES {
            assert!(shown.contains(source.title()), "{source:?}");
        }
        assert!(shown.contains("gh CLI"));
        assert!(shown.contains("claude.ai connector"));
        assert!(shown.contains("not checked yet"));
        assert!(shown.contains("Sources  4"));
    }

    #[test]
    fn space_turns_a_source_off_and_on() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        screen.row = row_of(Source::Slack);
        press(&mut screen, &mut app, KeyCode::Char(' '));
        assert!(!Source::Slack.enabled(&app.cfg));
        assert!(!saved_file(&app).contains("\"slack\""));
        assert!(render(&screen, &app).contains("○ off"));
        press(&mut screen, &mut app, KeyCode::Char(' '));
        assert!(Source::Slack.enabled(&app.cfg));
    }

    #[test]
    fn the_atlassian_connector_can_be_switched_to_rovo() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        screen.row = row_of(Source::Atlassian);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(render(&screen, &app).contains("Sources › Atlassian"));
        screen.row = 1;
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.cfg.atlassian.connector, "Atlassian_Rovo");
        assert!(saved_file(&app).contains("connector = \"Atlassian_Rovo\""));
        assert!(render(&screen, &app).contains("Atlassian Rovo connector"));
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.cfg.atlassian.connector, "Atlassian");
    }

    #[test]
    fn a_failing_source_is_shown_in_red_with_a_mark_in_the_sidebar() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        app.set_health(Source::Slack, Health::new(false, "not connected"));
        app.set_health(Source::GitHub, Health::new(true, "signed in as octocat"));
        let shown = render(&screen, &app);
        assert!(shown.contains("✕"));
        assert!(shown.contains("not connected"));
        assert!(shown.contains("signed in as octocat"));
        assert!(shown.contains("Sources  4 !"));
        screen.row = row_of(Source::Slack);
        assert!(render(&screen, &app).contains("Last check failed: not connected"));
        screen.row = row_of(Source::Slack);
        press(&mut screen, &mut app, KeyCode::Char(' '));
        assert!(!render(&screen, &app).contains(" !"));
    }

    #[test]
    fn t_starts_a_check_for_the_selected_source() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        screen.row = row_of(Source::GitHub);
        press(&mut screen, &mut app, KeyCode::Char('t'));
        assert!(app.checking.contains(&Source::GitHub));
        assert!(render(&screen, &app).contains("… checking"));
    }

    #[test]
    fn gmail_sign_in_rows_hand_off_to_the_terminal() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        screen.row = row_of(Source::Gmail);
        press(&mut screen, &mut app, KeyCode::Enter);
        screen.row = 3;
        assert!(matches!(
            press(&mut screen, &mut app, KeyCode::Enter),
            Action::SignIn(SignIn::GmailAppPassword)
        ));
        screen.row = 4;
        assert!(matches!(
            press(&mut screen, &mut app, KeyCode::Enter),
            Action::SignIn(SignIn::GmailGoogle)
        ));
        screen.row = 5;
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!screen.remove_armed);
        assert!(render(&screen, &app).contains("no sign-in saved"));
    }

    #[test]
    fn esc_closes_the_source_form_before_leaving_settings() {
        let mut app = app();
        app.view = View::Settings;
        let mut screen = SettingsScreen::default();
        open_sources(&mut screen, &mut app);
        screen.row = row_of(Source::Gmail);
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Esc);
        assert_eq!(screen.open_source, None);
        assert_eq!(screen.row_at(&app), Some(Row::Source(Source::Gmail)));
        assert_eq!(app.view, View::Settings);
    }

    fn open_slack(screen: &mut SettingsScreen, app: &mut App) {
        open_sources(screen, app);
        screen.row = row_of(Source::Slack);
        press(screen, app, KeyCode::Enter);
    }

    #[test]
    fn slack_can_switch_to_reading_with_a_token() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_slack(&mut screen, &mut app);
        screen.row = 1;
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.cfg.slack.mode, crate::config::SlackMode::Token);
        assert!(saved_file(&app).contains("mode = \"token\""));
        let shown = render(&screen, &app);
        assert!(shown.contains("‹ Slack token ›"));
        assert!(shown.contains("Enter to add a token"));
        assert!(screen.status.as_ref().is_some_and(|s| s.ok));
        press(&mut screen, &mut app, KeyCode::Left);
        assert_eq!(app.cfg.slack.mode, crate::config::SlackMode::Connector);
    }

    #[test]
    fn the_slack_token_row_hands_off_to_the_terminal() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        open_slack(&mut screen, &mut app);
        screen.row = 3;
        assert!(matches!(
            press(&mut screen, &mut app, KeyCode::Enter),
            Action::SignIn(SignIn::SlackToken)
        ));
        screen.row = 4;
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(!screen.remove_armed);
        assert!(render(&screen, &app).contains("no token saved"));
    }

    #[test]
    fn a_saved_slack_token_shows_and_forgetting_needs_two_presses() {
        let mut app = app();
        app.assume_slack_token(true);
        let mut screen = SettingsScreen::default();
        open_slack(&mut screen, &mut app);
        assert!(render(&screen, &app).contains("✓ saved in the Keychain"));
        screen.row = 4;
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(screen.remove_armed);
        assert!(render(&screen, &app).contains("Press Enter again to forget"));
        press(&mut screen, &mut app, KeyCode::Up);
        assert!(!screen.remove_armed);
    }

    fn to_section(screen: &mut SettingsScreen, app: &mut App, section: Section) {
        let digit = SECTIONS.iter().position(|s| *s == section).unwrap() + 1;
        let key = char::from_digit(digit as u32, 10).unwrap();
        press(screen, app, KeyCode::Char(key));
    }

    #[test]
    fn accounts_offer_claude_swap_when_it_is_missing() {
        let mut app = app();
        app.cfg.accounts.enabled = true;
        let mut screen = SettingsScreen::default();
        to_section(&mut screen, &mut app, Section::Accounts);
        let shown = render(&screen, &app);
        assert!(shown.contains("Use account switching"), "{shown}");
        assert!(shown.contains("+ Install claude-swap"), "{shown}");
        press(&mut screen, &mut app, KeyCode::Down);
        let action = press(&mut screen, &mut app, KeyCode::Enter);
        assert!(matches!(
            action,
            Action::Install {
                key: "cswap",
                update: false
            }
        ));
    }

    #[test]
    fn accounts_list_usage_and_enter_makes_one_active() {
        let mut app = app();
        app.assume_accounts("/opt/cswap", crate::accounts::tests::sample());
        let mut screen = SettingsScreen::default();
        to_section(&mut screen, &mut app, Section::Accounts);
        let shown = render(&screen, &app);
        assert!(shown.contains("me@alpha.com"), "{shown}");
        assert!(shown.contains("ACTIVE"), "{shown}");
        assert!(shown.contains("(2d old)"), "{shown}");
        assert!(shown.contains("Switch at"), "{shown}");
        for _ in 0..3 {
            press(&mut screen, &mut app, KeyCode::Down);
        }
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.active_email().as_deref(), Some("me@beta.net"));
        assert_eq!(app.cfg.accounts.run_as.unwrap().email, "me@beta.net");
    }

    #[test]
    fn switch_at_is_saved_to_the_config() {
        let mut app = app();
        app.assume_accounts("/opt/cswap", crate::accounts::tests::sample());
        let mut screen = SettingsScreen::default();
        to_section(&mut screen, &mut app, Section::Accounts);
        let row = screen
            .rows(&app)
            .iter()
            .position(|r| *r == Row::Setting(Field::SwitchAt))
            .unwrap();
        screen.row = row;
        press(&mut screen, &mut app, KeyCode::Left);
        assert_eq!(app.cfg.accounts.switch_at, 94);
        let file = std::fs::read_to_string(&app.paths.config_file).unwrap();
        assert!(file.contains("switch_at = 94"), "{file}");
    }

    #[test]
    fn apps_show_install_state_and_refuse_without_the_installer() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        to_section(&mut screen, &mut app, Section::Apps);
        assert!(render(&screen, &app).contains("Not installed"));
        app.remember_app_state("cswap", crate::apps::AppState::NeedsTool("uv"));
        let shown = render(&screen, &app);
        assert!(shown.contains("Needs uv"), "{shown}");
        let action = press(&mut screen, &mut app, KeyCode::Enter);
        assert!(matches!(action, Action::Nothing));
        assert!(screen.status.as_ref().unwrap().text.contains("astral.sh"));
        app.remember_app_state(
            "cswap",
            crate::apps::AppState::Installed {
                path: "/opt/cswap".into(),
                version: "0.26.0".into(),
            },
        );
        assert!(render(&screen, &app).contains("Installed 0.26.0"));
        let action = press(&mut screen, &mut app, KeyCode::Enter);
        assert!(matches!(action, Action::Install { update: true, .. }));
    }

    fn with_repo(app: &mut App, name: &str) {
        let cfg = config_edit::set_table(
            &app.paths.config_file,
            &["repos", name],
            &[
                ("path", Value::Text("/tmp/web".into())),
                ("base", Value::Text("main".into())),
                ("worktrees", Value::Text("/tmp/web.wt".into())),
            ],
        )
        .unwrap();
        app.apply_config(cfg);
    }

    fn add_board(screen: &mut SettingsScreen, app: &mut App, name: &str) {
        to_section(screen, app, Section::Boards);
        screen.row = app.boards.len();
        press(screen, app, KeyCode::Enter);
        type_text(screen, app, name);
        press(screen, app, KeyCode::Enter);
    }

    fn row_index(screen: &SettingsScreen, app: &App, row: Row) -> usize {
        screen.rows(app).iter().position(|r| *r == row).unwrap()
    }

    #[test]
    fn a_new_board_is_written_with_a_free_color_and_opens() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        add_board(&mut screen, &mut app, "Side Work");
        let file = saved_file(&app);
        assert!(file.contains("[boards.side-work]"), "{file}");
        assert!(file.contains("name = \"Side Work\""));
        assert!(file.contains("color = \"blue\""));
        assert_eq!(app.boards.len(), 2);
        assert_eq!(screen.open_board.as_deref(), Some("side-work"));
        assert!(render(&screen, &app).contains("Boards › Side Work"));
    }

    #[test]
    fn a_board_takes_a_repo_and_picks_its_own_sources() {
        let mut app = app();
        with_repo(&mut app, "acme/web");
        let mut screen = SettingsScreen::default();
        add_board(&mut screen, &mut app, "Work");
        screen.row = row_index(&screen, &app, Row::BoardRepo("acme/web".into()));
        press(&mut screen, &mut app, KeyCode::Char(' '));
        assert_eq!(app.board("work").repos, vec!["acme/web".to_string()]);
        assert!(app.board(MAIN_BOARD).repos.is_empty());
        let gmail = app.board("work").reads("gmail");
        screen.row = row_index(&screen, &app, Row::BoardSource(Source::Gmail));
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.board("work").reads("gmail"), !gmail);
        assert!(saved_file(&app).contains("sources = ["));
    }

    #[test]
    fn a_repo_on_another_board_is_refused() {
        let mut app = app();
        with_repo(&mut app, "acme/web");
        let mut screen = SettingsScreen::default();
        add_board(&mut screen, &mut app, "Work");
        screen.row = row_index(&screen, &app, Row::BoardRepo("acme/web".into()));
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Esc);
        add_board(&mut screen, &mut app, "Home");
        screen.row = row_index(&screen, &app, Row::BoardRepo("acme/web".into()));
        press(&mut screen, &mut app, KeyCode::Enter);
        assert!(app.board("home").repos.is_empty());
        assert!(render(&screen, &app).contains("Turn it off there first"));
    }

    #[test]
    fn board_numbers_and_choices_save_under_the_board() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        add_board(&mut screen, &mut app, "Work");
        screen.row = row_index(&screen, &app, Row::BoardPart(BoardPart::MaxWorkers));
        press(&mut screen, &mut app, KeyCode::Right);
        assert_eq!(app.board("work").max_workers, Some(1));
        screen.row = row_index(&screen, &app, Row::BoardPart(BoardPart::Autonomy));
        let before = app.board_autonomy("work");
        press(&mut screen, &mut app, KeyCode::Right);
        assert_ne!(app.board_autonomy("work"), before);
        assert_eq!(app.board_autonomy(MAIN_BOARD), before);
        screen.row = row_index(&screen, &app, Row::BoardPart(BoardPart::Filter));
        press(&mut screen, &mut app, KeyCode::Enter);
        type_text(&mut screen, &mut app, "src:github");
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.board("work").filter, "src:github");
        screen.row = row_index(&screen, &app, Row::BoardPart(BoardPart::MaxWorkers));
        press(&mut screen, &mut app, KeyCode::Left);
        assert_eq!(app.board("work").max_workers, None);
    }

    #[test]
    fn deleting_a_board_waits_for_its_workers_and_moves_kept_cards_to_main() {
        let mut app = app();
        let mut screen = SettingsScreen::default();
        add_board(&mut screen, &mut app, "Work");
        app.store.move_to_board("c", "work").unwrap();
        app.store.set_state("c", CardState::Running).unwrap();
        app.reload().unwrap();
        screen.row = row_index(&screen, &app, Row::BoardPart(BoardPart::Delete));
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.boards.len(), 2);
        assert!(render(&screen, &app).contains("Stop them first"));
        app.store.set_state("c", CardState::Review).unwrap();
        app.reload().unwrap();
        press(&mut screen, &mut app, KeyCode::Enter);
        press(&mut screen, &mut app, KeyCode::Enter);
        assert_eq!(app.boards.len(), 1);
        assert!(!saved_file(&app).contains("[boards.work]"));
        let card = app.store.card("c").unwrap().unwrap();
        assert_eq!(card.board_key(), MAIN_BOARD);
        assert!(screen.open_board.is_none());
    }

    #[test]
    fn the_main_board_cannot_be_deleted() {
        let app = app();
        assert!(
            !boards_view::rows(&app, Some(MAIN_BOARD)).contains(&Row::BoardPart(BoardPart::Delete))
        );
        assert!(app.board_delete_blocker(MAIN_BOARD).is_some());
    }
}
