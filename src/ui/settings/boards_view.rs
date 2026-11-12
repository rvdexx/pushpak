use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::{AUTONOMY_CHOICES, LABEL_WIDTH, Row, SettingsScreen, Status, Target};
use crate::app::App;
use crate::boards::{self, Board, BoardColor, MAIN_BOARD};
use crate::config_edit::{self, Value};
use crate::model::Autonomy;
use crate::sources::{SOURCES, Source};
use crate::ui::{Action, autonomy_color, autonomy_label, dim, one_line, palette, pill};

const MAX_REFRESH_MINUTES: i64 = 240;
const MAX_BOARD_WORKERS: i64 = 16;
const NAME_WIDTH: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BoardPart {
    Name,
    Color,
    Autonomy,
    RefreshMinutes,
    MaxWorkers,
    Filter,
    JiraJql,
    GmailQuery,
    ExtraInstructions,
    Delete,
}

const PARTS_BEFORE_LISTS: [BoardPart; 5] = [
    BoardPart::Name,
    BoardPart::Color,
    BoardPart::Autonomy,
    BoardPart::RefreshMinutes,
    BoardPart::MaxWorkers,
];

const PARTS_AFTER_LISTS: [BoardPart; 4] = [
    BoardPart::Filter,
    BoardPart::JiraJql,
    BoardPart::GmailQuery,
    BoardPart::ExtraInstructions,
];

impl BoardPart {
    pub(super) fn label(self) -> &'static str {
        match self {
            BoardPart::Name => "Name",
            BoardPart::Color => "Color",
            BoardPart::Autonomy => "Autonomy",
            BoardPart::RefreshMinutes => "Refresh every",
            BoardPart::MaxWorkers => "Worker limit",
            BoardPart::Filter => "Saved filter",
            BoardPart::JiraJql => "Jira JQL",
            BoardPart::GmailQuery => "Gmail query",
            BoardPart::ExtraInstructions => "Extra instructions",
            BoardPart::Delete => "Delete board",
        }
    }

    fn key(self) -> &'static str {
        match self {
            BoardPart::Name => "name",
            BoardPart::Color => "color",
            BoardPart::Autonomy => "autonomy",
            BoardPart::RefreshMinutes => "refresh_minutes",
            BoardPart::MaxWorkers => "max_workers",
            BoardPart::Filter => "filter",
            BoardPart::JiraJql => "jira_jql",
            BoardPart::GmailQuery => "gmail_query",
            BoardPart::ExtraInstructions => "extra_instructions",
            BoardPart::Delete => "",
        }
    }

    fn help(self) -> &'static str {
        match self {
            BoardPart::Name => "The name in the board strip, the picker and on the phone.",
            BoardPart::Color => "The board's color in the header, the strip and on the phone.",
            BoardPart::Autonomy => {
                "How much this board's workers may do without asking. A card can still override it with T."
            }
            BoardPart::RefreshMinutes => {
                "How often this board collects work on its own. 0 means only when you press r."
            }
            BoardPart::MaxWorkers => {
                "The most workers this board may run at once. The Mac limit in General always applies too. 0 means no board limit."
            }
            BoardPart::Filter => {
                "Cards must match this to show on the board. Words match title, repo and id. Also src:, repo:, kind:, state:, and - to leave out."
            }
            BoardPart::JiraJql => "The JQL this board's refresh uses to find Jira work.",
            BoardPart::GmailQuery => "The Gmail search this board's refresh uses.",
            BoardPart::ExtraInstructions => {
                "More guidance for this board's refresh, added after the general instructions."
            }
            BoardPart::Delete => {
                "Deletes the board. Inbox cards nobody edited are removed. Every other card moves to the main board."
            }
        }
    }

    fn is_text(self) -> bool {
        matches!(
            self,
            BoardPart::Name
                | BoardPart::Filter
                | BoardPart::JiraJql
                | BoardPart::GmailQuery
                | BoardPart::ExtraInstructions
        )
    }
}

pub(super) fn rows(app: &App, open: Option<&str>) -> Vec<Row> {
    let Some(key) = open else {
        return app
            .boards
            .iter()
            .map(|b| Row::Board(b.key.clone()))
            .chain([Row::AddBoard])
            .collect();
    };
    let mut rows: Vec<Row> = PARTS_BEFORE_LISTS
        .iter()
        .map(|p| Row::BoardPart(*p))
        .collect();
    rows.extend(app.cfg.repos.keys().cloned().map(Row::BoardRepo));
    rows.extend(SOURCES.into_iter().map(Row::BoardSource));
    rows.extend(PARTS_AFTER_LISTS.iter().map(|p| Row::BoardPart(*p)));
    if key != MAIN_BOARD {
        rows.push(Row::BoardPart(BoardPart::Delete));
    }
    rows
}

fn color_of(board: &Board) -> Color {
    let (r, g, b) = board.color.rgb();
    Color::Rgb(r, g, b)
}

fn on_off(on: bool) -> Span<'static> {
    if on {
        Span::styled(
            "● on ",
            Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
        )
    } else {
        dim("○ off")
    }
}

pub(super) fn clash(app: &App, board: &Board) -> Option<String> {
    let others = app.boards.iter().filter(|other| other.key != board.key);
    for other in others {
        if other.color == board.color {
            return Some(format!("same color as {}", other.name));
        }
        if let Some(source) = board.sources.iter().find(|s| other.reads(s)) {
            return Some(format!("reads {source} like {}", other.name));
        }
    }
    None
}

impl SettingsScreen {
    pub(super) fn board_title(&self, app: &App) -> Option<String> {
        let key = self.open_board.as_deref()?;
        Some(format!("Boards › {}", app.board(key).name))
    }

    pub(super) fn board_line(&self, app: &App, row: &Row, selected: bool) -> Line<'static> {
        let name_style = if selected {
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(palette::DIM)
        };
        match row {
            Row::Board(key) => {
                let board = app.board(key);
                let counts = app.board_counts(key);
                let mut spans = vec![
                    Span::styled("● ", Style::new().fg(color_of(board))),
                    Span::styled(
                        format!("{:<NAME_WIDTH$}", one_line(&board.name, NAME_WIDTH - 2)),
                        name_style,
                    ),
                    dim(format!(
                        "{} repos · {} sources · {} cards · {}",
                        board.repos.len(),
                        board.sources.len(),
                        counts.cards,
                        app.board_autonomy(key).as_str()
                    )),
                ];
                if let Some(warning) = clash(app, board) {
                    spans.push(Span::styled(
                        format!("  ⚠ {warning}"),
                        Style::new().fg(palette::YELLOW),
                    ));
                }
                Line::from(spans)
            }
            Row::AddBoard => {
                let value = self
                    .typing_span(Target::NewBoard)
                    .unwrap_or_else(|| dim("type a name, for example Work or Personal"));
                Line::from(vec![
                    Span::styled(
                        format!("{:<LABEL_WIDTH$}", "+ Add board"),
                        Style::new().fg(palette::GREEN).add_modifier(Modifier::BOLD),
                    ),
                    value,
                ])
            }
            Row::BoardRepo(repo) => {
                let mut spans = vec![Self::label(&format!("Repo {repo}"), selected)];
                spans.extend(self.repo_spans(app, repo));
                Line::from(spans)
            }
            Row::BoardSource(source) => {
                let board = self.open(app);
                Line::from(vec![
                    Self::label(&format!("Source {}", source.title()), selected),
                    on_off(board.is_some_and(|b| b.reads(source.key()))),
                ])
            }
            Row::BoardPart(part) => {
                let mut spans = vec![Self::label(part.label(), selected)];
                spans.extend(self.part_value(app, *part, selected));
                Line::from(spans)
            }
            _ => Line::default(),
        }
    }

    fn open<'a>(&self, app: &'a App) -> Option<&'a Board> {
        let key = self.open_board.as_deref()?;
        Some(app.board(key))
    }

    fn repo_spans(&self, app: &App, repo: &str) -> Vec<Span<'static>> {
        let Some(board) = self.open(app) else {
            return Vec::new();
        };
        match boards::repo_owner(&app.boards, repo) {
            Some(owner) if owner == board.key => vec![on_off(true)],
            Some(owner) => vec![dim("○ off"), dim(format!("  on {}", app.board(owner).name))],
            None => vec![dim("○ off")],
        }
    }

    fn part_value(&self, app: &App, part: BoardPart, selected: bool) -> Vec<Span<'static>> {
        if let Some(typing) = self.typing_span(Target::BoardPart(part)) {
            return vec![typing];
        }
        let Some(board) = self.open(app) else {
            return Vec::new();
        };
        let arrows = |inner: Span<'static>, accent: Color| -> Vec<Span<'static>> {
            if selected {
                vec![
                    Span::styled("‹ ", Style::new().fg(accent)),
                    inner,
                    Span::styled(" ›", Style::new().fg(accent)),
                ]
            } else {
                vec![inner]
            }
        };
        match part {
            BoardPart::Color => {
                arrows(pill(board.color.as_str(), color_of(board)), color_of(board))
            }
            BoardPart::Autonomy => {
                let mode = app.board_autonomy(&board.key);
                let mut spans = Vec::new();
                for choice in AUTONOMY_CHOICES {
                    if choice == mode {
                        spans.push(pill(autonomy_label(choice), autonomy_color(choice)));
                    } else {
                        spans.push(dim(format!(" {} ", autonomy_label(choice))));
                    }
                    spans.push(Span::raw(" "));
                }
                spans
            }
            BoardPart::RefreshMinutes => {
                let shown = Span::styled(
                    board.refresh_minutes.to_string(),
                    Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
                );
                let mut spans = arrows(shown, palette::BLUE);
                spans.push(dim(" min"));
                spans
            }
            BoardPart::MaxWorkers => match board.max_workers {
                Some(cap) => {
                    let shown = Span::styled(
                        cap.to_string(),
                        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
                    );
                    let mut spans = arrows(shown, palette::BLUE);
                    spans.push(dim(format!(" of {} on the Mac", app.cfg.max_workers)));
                    spans
                }
                None => arrows(dim("no board limit"), palette::BLUE),
            },
            BoardPart::Delete => {
                if self.remove_armed {
                    vec![pill("Press Enter again to delete", palette::RED)]
                } else {
                    vec![Span::styled(
                        "Delete this board",
                        Style::new().fg(palette::RED),
                    )]
                }
            }
            text_part => {
                let text = self.board_text(app, text_part);
                if text.trim().is_empty() {
                    vec![dim("not set")]
                } else {
                    vec![Span::styled(
                        one_line(&text, 60),
                        Style::new().fg(palette::TEXT),
                    )]
                }
            }
        }
    }

    fn board_text(&self, app: &App, part: BoardPart) -> String {
        let Some(board) = self.open(app) else {
            return String::new();
        };
        let raw = &board.settings;
        match part {
            BoardPart::Name => board.name.clone(),
            BoardPart::Filter => raw.filter.clone().unwrap_or_default(),
            BoardPart::JiraJql => raw.jira_jql.clone().unwrap_or_default(),
            BoardPart::GmailQuery => raw.gmail_query.clone().unwrap_or_default(),
            BoardPart::ExtraInstructions => raw.extra_instructions.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub(super) fn board_help(&self, app: &App, row: &Row) -> (String, &'static str) {
        let typing = self.input.is_some();
        match row {
            Row::Board(key) => {
                let board = app.board(key);
                let mut about = format!(
                    "{}. Repos: {}. Sources: {}.",
                    board.name,
                    if board.repos.is_empty() {
                        "none".to_string()
                    } else {
                        board.repos.join(", ")
                    },
                    board.sources.join(", ")
                );
                if let Some(warning) = clash(app, board) {
                    about.push_str(&format!(" Check this: {warning}."));
                }
                (
                    about,
                    "Enter to open and edit · the board strip uses this order",
                )
            }
            Row::AddBoard if typing => (
                "Type a name. You pick repos, sources and the rest after.".into(),
                "Enter to add · Esc to cancel",
            ),
            Row::AddBoard => (
                "Add a board with its own repos, sources, autonomy and color.".into(),
                "Enter to type a name",
            ),
            Row::BoardRepo(repo) => (
                format!(
                    "Cards from {repo} go to the board that has it on. A repo can be on only one board."
                ),
                "Enter or space to switch · saves at once",
            ),
            Row::BoardSource(source) => (
                format!("Whether this board's refresh reads {}.", source.title()),
                "Enter or space to switch · saves at once",
            ),
            Row::BoardPart(BoardPart::Delete) => (
                BoardPart::Delete.help().into(),
                "Enter twice to delete · Esc to go back",
            ),
            Row::BoardPart(part) if typing => (
                part.help().into(),
                "Enter to save · Esc to cancel · empty clears it",
            ),
            Row::BoardPart(part) if part.is_text() => {
                (part.help().into(), "Enter to type · saves at once")
            }
            Row::BoardPart(part) => (part.help().into(), "←→ to change · saves at once"),
            _ => (String::new(), ""),
        }
    }

    pub(super) fn change_board(&mut self, app: &mut App, row: &Row, step: i64) {
        let Some(key) = self.open_board.clone() else {
            return;
        };
        match row {
            Row::BoardRepo(repo) => self.toggle_repo(app, &key, repo),
            Row::BoardSource(source) => self.toggle_source_on_board(app, &key, *source),
            Row::BoardPart(part) => self.step_part(app, &key, *part, step),
            _ => {}
        }
    }

    fn step_part(&mut self, app: &mut App, key: &str, part: BoardPart, step: i64) {
        let board = app.board(key).clone();
        match part {
            BoardPart::Color => {
                let next = if step > 0 {
                    board.color.next()
                } else {
                    board.color.previous()
                };
                self.save(
                    app,
                    &["boards", key, part.key()],
                    Some(Value::Text(next.as_str().into())),
                );
            }
            BoardPart::Autonomy => {
                let count = AUTONOMY_CHOICES.len() as i64;
                let current = AUTONOMY_CHOICES
                    .iter()
                    .position(|a| *a == app.board_autonomy(key))
                    .unwrap_or(0) as i64;
                let next = AUTONOMY_CHOICES[(current + step).rem_euclid(count) as usize];
                self.set_autonomy(app, key, next);
            }
            BoardPart::RefreshMinutes => {
                let next = (board.refresh_minutes as i64 + step * 5).clamp(0, MAX_REFRESH_MINUTES);
                self.save_number(app, key, part, next);
            }
            BoardPart::MaxWorkers => {
                let current = board.max_workers.map(|c| c as i64).unwrap_or(0);
                let next = (current + step).clamp(0, MAX_BOARD_WORKERS);
                self.save_number(app, key, part, next);
            }
            _ => {}
        }
    }

    fn save_number(&mut self, app: &mut App, key: &str, part: BoardPart, value: i64) {
        if key == MAIN_BOARD && part == BoardPart::RefreshMinutes {
            self.save(app, &["refresh_minutes"], Some(Value::Int(value)));
            return;
        }
        let stored = match part {
            BoardPart::MaxWorkers if value == 0 => None,
            _ => Some(Value::Int(value)),
        };
        self.save(app, &["boards", key, part.key()], stored);
    }

    fn set_autonomy(&mut self, app: &mut App, key: &str, mode: Autonomy) {
        if let Err(err) = app.set_board_autonomy(key, mode) {
            return self.fail(format!("{err:#}"));
        }
        let path: Vec<&str> = if key == MAIN_BOARD {
            vec!["autonomy"]
        } else {
            vec!["boards", key, "autonomy"]
        };
        self.save(app, &path, Some(Value::Text(mode.as_str().into())));
    }

    fn toggle_repo(&mut self, app: &mut App, key: &str, repo: &str) {
        let owner = boards::repo_owner(&app.boards, repo).map(str::to_string);
        let mut repos = app.board(key).repos.clone();
        match owner.as_deref() {
            Some(owner) if owner == key => repos.retain(|r| r != repo),
            Some(owner) if owner != MAIN_BOARD => {
                let name = app.board(owner).name.clone();
                return self.fail(format!("{repo} is on {name}. Turn it off there first."));
            }
            _ => repos.push(repo.to_string()),
        }
        let main_list = app
            .board(MAIN_BOARD)
            .settings
            .repos
            .clone()
            .filter(|_| owner.as_deref() == Some(MAIN_BOARD) && key != MAIN_BOARD)
            .map(|list| list.into_iter().filter(|r| r != repo).collect::<Vec<_>>());
        self.save_with(app, |file| {
            if let Some(list) = main_list {
                config_edit::set(file, &["boards", MAIN_BOARD, "repos"], Value::List(list))?;
            }
            config_edit::set(file, &["boards", key, "repos"], Value::List(repos))
        });
    }

    fn toggle_source_on_board(&mut self, app: &mut App, key: &str, source: Source) {
        let mut sources = app.board(key).sources.clone();
        if sources.iter().any(|s| s == source.key()) {
            sources.retain(|s| s != source.key());
        } else {
            sources.push(source.key().to_string());
        }
        let path: Vec<&str> = if key == MAIN_BOARD {
            vec!["collector", "sources"]
        } else {
            vec!["boards", key, "sources"]
        };
        self.save(app, &path, Some(Value::List(sources)));
    }

    pub(super) fn edit_board(&mut self, app: &mut App, row: Row) -> Action {
        match row {
            Row::Board(key) => {
                self.open_board = Some(key);
                self.row = 0;
            }
            Row::AddBoard => self.type_into(Target::NewBoard, String::new()),
            Row::BoardPart(BoardPart::Delete) => self.delete_board(app),
            Row::BoardPart(part) if part.is_text() => {
                let current = self.board_text(app, part);
                self.type_into(Target::BoardPart(part), current);
            }
            other => self.change_board(app, &other, 1),
        }
        Action::Nothing
    }

    pub(super) fn commit_board_part(&mut self, app: &mut App, part: BoardPart, typed: String) {
        let Some(key) = self.open_board.clone() else {
            return;
        };
        let stored = if typed.is_empty() {
            None
        } else {
            Some(Value::Text(typed))
        };
        self.save(app, &["boards", &key, part.key()], stored);
    }

    pub(super) fn add_board(&mut self, app: &mut App, typed: &str) {
        let name = typed.trim();
        let key = boards::key_from_name(name);
        if key.is_empty() {
            return self.fail("Type a name with at least one letter or digit.".into());
        }
        if boards::exists(&app.boards, &key) {
            return self.fail(format!("A board called {name} already exists."));
        }
        let used: Vec<BoardColor> = app.boards.iter().map(|b| b.color).collect();
        let color = BoardColor::ALL
            .into_iter()
            .find(|c| !used.contains(c))
            .unwrap_or_default();
        let table = [
            ("name", Value::Text(name.to_string())),
            ("color", Value::Text(color.as_str().into())),
            ("repos", Value::List(Vec::new())),
        ];
        let added = self.save_with(app, |file| {
            config_edit::set_table(file, &["boards", &key], &table)
        });
        if added {
            self.status = Some(Status {
                text: format!("added {name} ✓"),
                ok: true,
            });
            self.open_board = Some(key);
            self.row = 0;
        }
    }

    fn delete_board(&mut self, app: &mut App) {
        let Some(key) = self.open_board.clone() else {
            return;
        };
        if let Some(reason) = app.board_delete_blocker(&key) {
            return self.fail(reason);
        }
        if !self.remove_armed {
            self.remove_armed = true;
            return;
        }
        self.remove_armed = false;
        let name = app.board(&key).name.clone();
        let (deleted, moved) = match app.retire_board(&key) {
            Ok(counts) => counts,
            Err(err) => return self.fail(format!("{err:#}")),
        };
        let removed = self.save_with(app, |file| config_edit::remove(file, &["boards", &key]));
        if removed {
            self.status = Some(Status {
                text: format!(
                    "deleted {name}: {deleted} inbox cards removed, {moved} moved to main ✓"
                ),
                ok: true,
            });
            self.open_board = None;
            self.row = app.boards.len().saturating_sub(1);
        }
    }

    pub(super) fn close_board(&mut self, app: &App) -> bool {
        let Some(key) = self.open_board.take() else {
            return false;
        };
        self.row = app.boards.iter().position(|b| b.key == key).unwrap_or(0);
        true
    }
}
