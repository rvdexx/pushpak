use std::process::{Command, ExitStatus};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, List, ListItem, ListState, Padding, Paragraph, Wrap};

mod look;
mod popup;
mod settings;

use crate::accounts::{self, Usage};
use crate::app::{App, View};
use crate::apps;
use crate::board::{self, Column, Step};
use crate::boards::Board;
use crate::config::SlackMode;
use crate::model::{Autonomy, Card, CardState};
use crate::server::Incoming;
use popup::ApprovalPopup;
use settings::{Field, SettingsScreen, SignIn};

const USAGE_WARN_PCT: f64 = 70.0;
const POLL: Duration = Duration::from_millis(200);
const AWAY_POLL: Duration = Duration::from_millis(50);
const PAUSED_RUN_SCRIPT: &str =
    "\"$0\" \"$@\"; code=$?; printf '\\nPress Enter to go back to Pushpak. '; read _; exit $code";

enum Mode {
    Normal,
    DenyNote { approval_id: String, buffer: String },
    BoardPicker { at: usize },
    Filter { buffer: String },
}

enum Action {
    Nothing,
    Quit,
    EditBrief(String),
    EditApproval(String),
    EditSetting(Field),
    SignIn(SignIn),
    Install { key: &'static str, update: bool },
    AttachWorker(String),
    NewCard { start: bool },
}

pub fn run(app: &mut App, incoming: Receiver<Incoming>) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, app, &incoming);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
) -> Result<()> {
    let mut mode = Mode::Normal;
    let mut popup = ApprovalPopup::default();
    let mut settings = SettingsScreen::default();
    loop {
        while let Ok(message) = incoming.try_recv() {
            app.handle(message)?;
        }
        app.tick()?;
        popup.forget_decided(app);
        let look = look::Look::for_config(&app.cfg.terminal);
        terminal.draw(|frame| {
            draw(frame, app, &mode, &popup, &settings);
            look.finish(frame.buffer_mut());
        })?;
        if !event::poll(POLL)? {
            continue;
        }
        let TermEvent::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let action = match handle_key(app, &mut mode, &mut popup, &mut settings, key)? {
            Action::Nothing => app
                .take_attach_request()
                .map_or(Action::Nothing, Action::AttachWorker),
            other => other,
        };
        match action {
            Action::Nothing => {}
            Action::Quit => return Ok(()),
            Action::EditBrief(id) => {
                let current = app
                    .cards
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.brief.clone())
                    .unwrap_or_default();
                if let Some(edited) = with_editor(terminal, app, incoming, &current, "md")?
                    && edited.trim() != current.trim()
                {
                    app.save_brief(&id, edited.trim())?;
                    app.say("Brief saved");
                }
            }
            Action::NewCard { start } => {
                let idea = with_editor(terminal, app, incoming, "", "md")?.unwrap_or_default();
                app.add_own_card(&idea, start)?;
            }
            Action::EditSetting(field) => {
                let current = settings.long_text(app, field);
                if let Some(edited) = with_editor(terminal, app, incoming, &current, "md")?
                    && edited.trim() != current.trim()
                {
                    settings.save_long_text(app, field, &edited);
                }
            }
            Action::SignIn(how) => {
                let saved = sign_in(terminal, app, incoming, how)?;
                app.forget_gmail_reader();
                app.forget_slack_token();
                if saved && how == SignIn::SlackToken && app.cfg.slack.mode != SlackMode::Token {
                    settings.set_slack_mode(app, "token");
                }
                app.check_source(how.source());
            }
            Action::Install { key, update } => install_app(terminal, app, incoming, key, update)?,
            Action::AttachWorker(session) => {
                let back = attach_worker(terminal, app, incoming, &session)?;
                app.say(back);
            }
            Action::EditApproval(id) => {
                let Some(approval) = app.approvals.iter().find(|a| a.id == id).cloned() else {
                    continue;
                };
                let Some(edited) = with_editor(terminal, app, incoming, &approval.input, "json")?
                else {
                    continue;
                };
                match serde_json::from_str(&edited) {
                    Ok(value) => {
                        app.decide(&id, true, "edited by the user before sending", Some(value))?
                    }
                    Err(err) => app.say(format!(
                        "Edited draft is not valid JSON, nothing sent: {err}"
                    )),
                }
            }
        }
    }
}

fn attach_worker(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
    session: &str,
) -> Result<String> {
    let back_key = crate::tmux::bind_back_key(&app.cfg.session_prefix, None).ok();
    ratatui::restore();
    let mut attach = Command::new("tmux");
    attach.args(["attach-session", "-t", &format!("={session}")]);
    let status = run_while_serving(&mut attach, app, incoming);
    if let Some(key) = back_key {
        let _ = key.restore();
    }
    let _ = std::mem::replace(terminal, ratatui::init());
    terminal.clear()?;
    Ok(match status {
        Ok(s) if s.success() => format!("Back on the board from {session}"),
        Ok(s) => format!("tmux attach to {session} ended with {s}"),
        Err(err) => format!("Could not run tmux attach: {err}"),
    })
}

fn run_while_serving(
    command: &mut Command,
    app: &mut App,
    incoming: &Receiver<Incoming>,
) -> Result<ExitStatus> {
    let mut child = command.spawn()?;
    loop {
        while let Ok(message) = incoming.try_recv() {
            if let Err(err) = app.handle(message) {
                app.say(format!(
                    "Could not handle a worker message while away from the board: {err:#}"
                ));
            }
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        thread::sleep(AWAY_POLL);
    }
}

fn run_in_terminal<S: AsRef<std::ffi::OsStr>>(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
    program: &std::path::Path,
    args: &[S],
) -> Result<bool> {
    ratatui::restore();
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(PAUSED_RUN_SCRIPT)
        .arg(program)
        .args(args);
    let status = run_while_serving(&mut command, app, incoming);
    let _ = std::mem::replace(terminal, ratatui::init());
    terminal.clear()?;
    Ok(matches!(status, Ok(done) if done.success()))
}

fn install_app(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
    key: &'static str,
    update: bool,
) -> Result<()> {
    let Some(external) = apps::by_key(key) else {
        return Ok(());
    };
    let (tool, args) = match apps::install_command(external, update) {
        Ok(found) => found,
        Err(err) => {
            app.say(format!("{err:#}"));
            return Ok(());
        }
    };
    let done = run_in_terminal(terminal, app, incoming, &tool, &args)?;
    app.forget_app_state(key);
    let verb = if update { "updated" } else { "installed" };
    app.say(if done {
        format!("{} {verb}", external.title())
    } else {
        format!("{} was not {verb}; nothing changed", external.title())
    });
    Ok(())
}

fn sign_in(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
    how: SignIn,
) -> Result<bool> {
    let exe = app.exe.clone();
    let saved = run_in_terminal(terminal, app, incoming, &exe, how.auth_args())?;
    let title = how.source().title();
    if saved {
        app.say(format!("{title} sign-in saved"));
    } else {
        app.say(format!("{title} sign-in did not finish; nothing changed"));
    }
    Ok(saved)
}

fn with_editor(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    incoming: &Receiver<Incoming>,
    text: &str,
    extension: &str,
) -> Result<Option<String>> {
    let file = std::env::temp_dir().join(format!("pushpak-{}.{extension}", uuid::Uuid::new_v4()));
    std::fs::write(&file, text)?;
    ratatui::restore();
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let mut edit = Command::new("sh");
    edit.arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(&file);
    let status = run_while_serving(&mut edit, app, incoming);
    let _ = std::mem::replace(terminal, ratatui::init());
    terminal.clear()?;
    let edited = std::fs::read_to_string(&file).ok();
    let _ = std::fs::remove_file(&file);
    Ok(match status {
        Ok(s) if s.success() => edited,
        _ => None,
    })
}

fn move_on_board(app: &mut App, direction: Step) -> Result<()> {
    let grouped = board::visible_columns(&app.cards, &app.visible);
    match board::step(&grouped, app.selected, direction) {
        Some(index) => app.select_index(index),
        None => Ok(()),
    }
}

fn handle_key(
    app: &mut App,
    mode: &mut Mode,
    popup: &mut ApprovalPopup,
    settings: &mut SettingsScreen,
    key: KeyEvent,
) -> Result<Action> {
    if let Mode::DenyNote {
        approval_id,
        buffer,
    } = mode
    {
        match key.code {
            KeyCode::Esc => {
                let _ = std::mem::replace(mode, Mode::Normal);
            }
            KeyCode::Enter => {
                let (id, note) = (approval_id.clone(), buffer.trim().to_string());
                let _ = std::mem::replace(mode, Mode::Normal);
                app.decide(&id, false, &note, None)?;
            }
            KeyCode::Backspace => {
                buffer.pop();
            }
            KeyCode::Char(c) => buffer.push(c),
            _ => {}
        }
        return Ok(Action::Nothing);
    }
    if let Mode::Filter { buffer } = mode {
        match key.code {
            KeyCode::Esc => {
                let _ = std::mem::replace(mode, Mode::Normal);
                app.set_quick_filter("")?;
            }
            KeyCode::Enter => {
                let _ = std::mem::replace(mode, Mode::Normal);
            }
            KeyCode::Backspace => {
                buffer.pop();
                let typed = buffer.clone();
                app.set_quick_filter(&typed)?;
            }
            KeyCode::Char(c) => {
                buffer.push(c);
                let typed = buffer.clone();
                app.set_quick_filter(&typed)?;
            }
            _ => {}
        }
        return Ok(Action::Nothing);
    }
    if let Mode::BoardPicker { at } = mode {
        let count = app.boards.len().max(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('B') | KeyCode::Char('q') => {
                let _ = std::mem::replace(mode, Mode::Normal);
            }
            KeyCode::Char('j') | KeyCode::Down => *at = (*at + 1) % count,
            KeyCode::Char('k') | KeyCode::Up => *at = (*at + count - 1) % count,
            KeyCode::Char(digit @ '1'..='9') => {
                let position = digit as usize - '1' as usize;
                let _ = std::mem::replace(mode, Mode::Normal);
                app.switch_board_at(position)?;
            }
            KeyCode::Enter => {
                let position = *at;
                let _ = std::mem::replace(mode, Mode::Normal);
                app.switch_board_at(position)?;
            }
            _ => {}
        }
        return Ok(Action::Nothing);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Ok(Action::Quit);
    }
    if popup.is_open(app, mode) {
        return popup.handle_key(app, mode, key);
    }
    if app.view == View::Settings {
        return settings.handle_key(app, key);
    }
    match (app.view, key.code) {
        (_, KeyCode::Char('q')) => return Ok(Action::Quit),
        (_, KeyCode::Char('?')) => {
            app.view = if app.view == View::Help {
                View::Board
            } else {
                View::Help
            }
        }
        (View::Board, KeyCode::Esc) if !app.quick_filter.is_empty() => app.set_quick_filter("")?,
        (_, KeyCode::Esc) => app.view = View::Board,
        (View::Board, KeyCode::Char('/')) => {
            let buffer = app.quick_filter.clone();
            let _ = std::mem::replace(mode, Mode::Filter { buffer });
        }
        (_, KeyCode::Char('a')) => {
            app.view = if app.view == View::Approvals {
                View::Board
            } else {
                View::Approvals
            };
            app.reload()?;
        }
        (View::Board, KeyCode::Char('j') | KeyCode::Down) => move_on_board(app, Step::Down)?,
        (View::Board, KeyCode::Char('k') | KeyCode::Up) => move_on_board(app, Step::Up)?,
        (View::Board, KeyCode::Char('h') | KeyCode::Left) => move_on_board(app, Step::Left)?,
        (View::Board, KeyCode::Char('l') | KeyCode::Right) => move_on_board(app, Step::Right)?,
        (View::Board, KeyCode::Char('g') | KeyCode::Home) => move_on_board(app, Step::Top)?,
        (View::Board, KeyCode::Char('G') | KeyCode::End) => move_on_board(app, Step::Bottom)?,
        (_, KeyCode::Char('j') | KeyCode::Down) => app.move_selection(1)?,
        (_, KeyCode::Char('k') | KeyCode::Up) => app.move_selection(-1)?,
        (_, KeyCode::Char('g') | KeyCode::Home) => app.move_selection(-10_000)?,
        (_, KeyCode::Char('G') | KeyCode::End) => app.move_selection(10_000)?,
        (_, KeyCode::Char('r')) => app.start_refresh(),
        (_, KeyCode::Char('R')) => app.refresh_all(),
        (_, KeyCode::Char('t')) => app.toggle_board_autonomy()?,
        (_, KeyCode::Char(']')) => app.step_board(1)?,
        (_, KeyCode::Char('[')) => app.step_board(-1)?,
        (View::Board, KeyCode::Char(digit @ '1'..='9')) => {
            app.switch_board_at(digit as usize - '1' as usize)?
        }
        (_, KeyCode::Char('B')) if app.boards.len() > 1 => {
            let at = app
                .boards
                .iter()
                .position(|b| b.key == app.active_board)
                .unwrap_or(0);
            let _ = std::mem::replace(mode, Mode::BoardPicker { at });
        }
        (View::Approvals, KeyCode::Char('y')) => {
            if let Some(id) = app
                .approvals
                .get(app.approval_selected)
                .map(|a| a.id.clone())
            {
                app.decide(&id, true, "", None)?;
            }
        }
        (View::Approvals, KeyCode::Char('n')) => {
            if let Some(id) = app
                .approvals
                .get(app.approval_selected)
                .map(|a| a.id.clone())
            {
                let _ = std::mem::replace(
                    mode,
                    Mode::DenyNote {
                        approval_id: id,
                        buffer: String::new(),
                    },
                );
            }
        }
        (View::Approvals, KeyCode::Char('E')) => {
            if let Some(id) = app
                .approvals
                .get(app.approval_selected)
                .map(|a| a.id.clone())
            {
                return Ok(Action::EditApproval(id));
            }
        }
        (View::Approvals, KeyCode::Enter) => {
            if let Some(card_id) = app
                .approvals
                .get(app.approval_selected)
                .map(|a| a.card_id.clone())
            {
                app.select_card_by_id(&card_id);
                app.start_selected()?;
            }
        }
        (View::Board, KeyCode::Char(',') | KeyCode::Char('S')) => app.view = View::Settings,
        (View::Board, KeyCode::Enter | KeyCode::Char('s')) => app.start_selected()?,
        (View::Board, KeyCode::Char('e')) => match app.selected_card() {
            Some(card) if app.is_drafting(&card.id) => {
                app.say("Still drafting the prompt for this card. Edit it when the draft is ready.")
            }
            Some(card) => return Ok(Action::EditBrief(card.id.clone())),
            None => {}
        },
        (View::Board, KeyCode::Char('n')) => return Ok(Action::NewCard { start: true }),
        (View::Board, KeyCode::Char('N')) => return Ok(Action::NewCard { start: false }),
        (View::Board, KeyCode::Char('T')) => app.toggle_card_autonomy()?,
        (View::Board, KeyCode::Char('A')) => app.cycle_account()?,
        (View::Board, KeyCode::Char('U')) if app.interrupted > 0 => {
            app.resume_interrupted()?;
        }
        (View::Board, KeyCode::Char('X')) if app.interrupted > 0 => {
            app.keep_interrupted_stopped()?;
        }
        (View::Board, KeyCode::Char('x')) => app.stop_selected()?,
        (View::Board, KeyCode::Char('w')) => app.open_selected_in_new_window(),
        (View::Board, KeyCode::Char('d')) => app.close_selected()?,
        (View::Board, KeyCode::Char('o')) => {
            if let Some(card) = app.selected_card().filter(|c| !c.url.is_empty()) {
                let _ = Command::new("open").arg(&card.url).spawn();
            }
        }
        _ => {}
    }
    Ok(Action::Nothing)
}

mod palette {
    use ratatui::style::Color;

    pub const BG: Color = Color::Rgb(17, 18, 27);
    pub const TEXT: Color = Color::Rgb(192, 202, 245);
    pub const DIM: Color = Color::Rgb(115, 122, 162);
    pub const FAINT: Color = Color::Rgb(65, 72, 104);
    pub const CARD: Color = Color::Rgb(30, 33, 48);
    pub const CARD_SELECTED: Color = Color::Rgb(44, 49, 72);
    pub const PANEL: Color = Color::Rgb(24, 26, 38);
    pub const INK: Color = Color::Rgb(20, 22, 32);
    pub const BLUE: Color = Color::Rgb(122, 162, 247);
    pub const GREEN: Color = Color::Rgb(158, 206, 106);
    pub const YELLOW: Color = Color::Rgb(224, 175, 104);
    pub const MAGENTA: Color = Color::Rgb(187, 154, 247);
    pub const RED: Color = Color::Rgb(247, 118, 142);
    pub const CYAN: Color = Color::Rgb(125, 207, 255);
    pub const ORANGE: Color = Color::Rgb(255, 158, 100);
}

const CARD_HEIGHT: u16 = 5;
const COLUMN_HEADER_HEIGHT: u16 = 2;
const ACTIVITY_WIDTH: usize = 140;

fn draw(
    frame: &mut Frame,
    app: &App,
    mode: &Mode,
    popup: &ApprovalPopup,
    settings: &SettingsScreen,
) {
    let [header, strip, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(2),
    ])
    .areas(frame.area());
    frame.render_widget(header_line(app), header);
    if app.boards.len() > 1 {
        frame.render_widget(board_strip(app), strip);
    }
    match app.view {
        View::Board => draw_board(frame, app, body),
        View::Approvals => draw_approvals(frame, app, body),
        View::Help => draw_help(frame, body),
        View::Settings => settings.draw(frame, app, body),
    }
    frame.render_widget(footer_lines(app, mode, settings), footer);
    if popup.is_open(app, mode) {
        popup.draw(frame, app, mode);
    }
    if let Mode::BoardPicker { at } = mode {
        draw_board_picker(frame, app, *at);
    }
}

fn draw_board_picker(frame: &mut Frame, app: &App, at: usize) {
    let height = app.boards.len() as u16 + 4;
    let width = 52.min(frame.area().width);
    let area = centered(frame.area(), width, height);
    frame.render_widget(ratatui::widgets::Clear, area);
    let block = panel("Boards", board_color(app.active()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines = Vec::new();
    for (position, board) in app.boards.iter().enumerate() {
        let counts = app.board_counts(&board.key);
        let marker = if position == at { "▸ " } else { "  " };
        let mut spans = vec![
            Span::styled(marker, Style::new().fg(palette::TEXT)),
            Span::styled("● ", Style::new().fg(board_color(board))),
        ];
        let name_style = if position == at {
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(palette::TEXT)
        };
        let number = if position < 9 {
            format!("{} ", position + 1)
        } else {
            "  ".to_string()
        };
        spans.push(dim(number));
        spans.push(Span::styled(board.name.clone(), name_style));
        spans.push(dim(format!(
            "  {} cards · {} running · {}",
            counts.cards,
            counts.live,
            app.board_autonomy(&board.key).as_str()
        )));
        if counts.needs_you + counts.approvals > 0 {
            spans.push(Span::styled(
                format!("  ⚑{}", counts.needs_you + counts.approvals),
                Style::new().fg(palette::YELLOW),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::default());
    lines.push(key_hints(&[
        ("j/k", "move"),
        ("Enter", "open"),
        ("Esc", "close"),
    ]));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn centered(outer: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(outer.width);
    let height = height.min(outer.height);
    Rect {
        x: outer.x + (outer.width - width) / 2,
        y: outer.y + (outer.height - height) / 2,
        width,
        height,
    }
}

fn board_color(board: &Board) -> Color {
    let (r, g, b) = board.color.rgb();
    Color::Rgb(r, g, b)
}

fn brand_label(app: &App) -> String {
    if app.boards.len() > 1 {
        format!(" 🪷 Pushpak · {} ", app.active().name)
    } else {
        " 🪷 Pushpak ".to_string()
    }
}

fn board_strip(app: &App) -> Paragraph<'static> {
    let mut spans = vec![Span::raw(" ")];
    for (position, board) in app.boards.iter().enumerate() {
        let color = board_color(board);
        let counts = app.board_counts(&board.key);
        let number = if position < 9 {
            format!("{} ", position + 1)
        } else {
            String::new()
        };
        if board.key == app.active_board {
            spans.push(Span::styled(
                format!(" {number}{} ", board.name),
                Style::new()
                    .fg(palette::INK)
                    .bg(color)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled("● ", Style::new().fg(color)));
            spans.push(Span::styled(
                format!("{number}{}", board.name),
                Style::new().fg(palette::TEXT),
            ));
        }
        spans.push(dim(format!(" {}", counts.cards)));
        let waiting = counts.needs_you + counts.approvals;
        if waiting > 0 {
            spans.push(Span::styled(
                format!(" ⚑{waiting}"),
                Style::new()
                    .fg(palette::YELLOW)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if app.refresh_pending(&board.key) {
            spans.push(Span::styled(" ↻", Style::new().fg(palette::CYAN)));
        }
        spans.push(Span::raw("   "));
    }
    spans.push(dim("[ ] switch · B boards"));
    Paragraph::new(Line::from(spans))
}

fn pill(text: impl Into<String>, background: Color) -> Span<'static> {
    Span::styled(
        format!(" {} ", text.into()),
        Style::new()
            .fg(palette::INK)
            .bg(background)
            .add_modifier(Modifier::BOLD),
    )
}

fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(palette::DIM))
}

fn autonomy_color(autonomy: Autonomy) -> Color {
    match autonomy {
        Autonomy::Ask => palette::YELLOW,
        Autonomy::Autopilot => palette::CYAN,
        Autonomy::Autonomous => palette::RED,
    }
}

fn autonomy_label(autonomy: Autonomy) -> &'static str {
    match autonomy {
        Autonomy::Ask => "ASK FIRST",
        Autonomy::Autopilot => "AUTOPILOT",
        Autonomy::Autonomous => "AUTONOMOUS",
    }
}

fn header_line(app: &App) -> Paragraph<'static> {
    let refresh = if app.refresh.running {
        "refreshing…".to_string()
    } else {
        match app.last_refresh(&app.active_board) {
            Some(at) => format!("refreshed {}", at.format("%H:%M")),
            None => "never refreshed · press r".to_string(),
        }
    };
    let approvals = app.approvals.len();
    let approvals_span = if approvals > 0 {
        pill(format!("{approvals} TO APPROVE · a"), palette::YELLOW)
    } else {
        dim("no approvals waiting")
    };
    let workers = format!("{}/{}", app.live_workers(), app.cfg.max_workers);
    let mut spans = vec![
        Span::styled(
            brand_label(app),
            Style::new()
                .fg(palette::INK)
                .bg(board_color(app.active()))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        pill(
            autonomy_label(app.board_autonomy(&app.active_board)),
            autonomy_color(app.board_autonomy(&app.active_board)),
        ),
    ];
    spans.extend(account_spans(app));
    spans.extend([
        Span::raw("   "),
        dim("workers "),
        Span::styled(
            workers,
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::raw("   "),
        approvals_span,
        Span::raw("   "),
        dim(refresh),
    ]);
    Paragraph::new(Line::from(spans))
}

fn usage_color(pct: f64, switch_at: u32) -> Color {
    if pct >= f64::from(switch_at) {
        palette::RED
    } else if pct >= USAGE_WARN_PCT {
        palette::YELLOW
    } else {
        palette::GREEN
    }
}

pub(super) fn usage_spans(usage: &Usage, switch_at: u32) -> Vec<Span<'static>> {
    let live = usage.is_live();
    let mut spans = Vec::new();
    for (name, window) in [
        (accounts::FIVE_HOUR, &usage.five_hour),
        (accounts::SEVEN_DAY, &usage.seven_day),
    ] {
        let Some(window) = window else { continue };
        spans.push(dim(format!(" {name} ")));
        let style = if live {
            Style::new()
                .fg(usage_color(window.pct, switch_at))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(palette::DIM)
        };
        spans.push(Span::styled(format!("{:.0}%", window.pct), style));
    }
    if !live {
        if let Some(age) = usage.age_secs.filter(|_| !spans.is_empty()) {
            spans.push(dim(format!(" ({} old)", accounts::age_text(age))));
        }
        spans.push(Span::styled(
            format!(" · {}", usage.status_label()),
            Style::new().fg(palette::YELLOW),
        ));
    }
    spans
}

fn account_spans(app: &App) -> Vec<Span<'static>> {
    let Some(account) = app.accounts_ready().then(|| app.active_account()).flatten() else {
        return Vec::new();
    };
    let mut spans = vec![
        Span::raw("   "),
        Span::styled("◉ ", Style::new().fg(palette::CYAN)),
        Span::styled(
            app.account_label(&account.email),
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    spans.extend(usage_spans(&account.usage, app.cfg.accounts.switch_at));
    spans
}

fn column_color(column: Column) -> Color {
    match column {
        Column::ToDo => palette::BLUE,
        Column::Running => palette::GREEN,
        Column::NeedsYou => palette::YELLOW,
        Column::Review => palette::MAGENTA,
        Column::Done => palette::DIM,
    }
}

fn state_color(state: CardState) -> Color {
    match state {
        CardState::NeedsYou => palette::YELLOW,
        CardState::Running => palette::GREEN,
        CardState::Queued => palette::CYAN,
        CardState::Review => palette::MAGENTA,
        CardState::Inbox => palette::BLUE,
        CardState::Stopped => palette::ORANGE,
        CardState::Failed => palette::RED,
        CardState::Done => palette::DIM,
    }
}

fn source_badge(source: &str) -> (&'static str, Color) {
    match source {
        "github" => ("GH", palette::TEXT),
        "jira" => ("JIRA", palette::BLUE),
        "slack" => ("SLACK", palette::MAGENTA),
        "gmail" => ("MAIL", palette::RED),
        "own" => ("MINE", palette::GREEN),
        _ => ("··", palette::DIM),
    }
}

fn draw_board(frame: &mut Frame, app: &App, area: Rect) {
    if app.visible.is_empty() {
        let headline = if app.boards.len() > 1 {
            format!("No cards on {} yet", app.active().name)
        } else {
            "No cards yet".to_string()
        };
        let message = Paragraph::new(vec![
            Line::default(),
            Line::from(Span::styled(
                headline,
                Style::new().fg(palette::TEXT).bold(),
            )),
            Line::from(dim(
                "Press r to collect your work, or n to add your own idea.",
            )),
        ])
        .centered();
        frame.render_widget(message, area);
        return;
    }
    let detail_height = (area.height * 2 / 5).clamp(10, 18);
    let show_detail = area.height >= detail_height + 12;
    let [lanes, detail] = Layout::vertical([
        Constraint::Min(8),
        Constraint::Length(if show_detail { detail_height } else { 0 }),
    ])
    .areas(area);
    let grouped = board::visible_columns(&app.cards, &app.visible);
    let areas = Layout::horizontal(Column::ALL.map(|_| Constraint::Fill(1)))
        .spacing(1)
        .split(lanes);
    for ((column, members), column_area) in Column::ALL.iter().zip(grouped.iter()).zip(areas.iter())
    {
        draw_column(frame, app, *column, members, *column_area);
    }
    if show_detail {
        draw_detail(frame, app, detail);
    }
}

fn draw_column(frame: &mut Frame, app: &App, column: Column, members: &[usize], area: Rect) {
    let color = column_color(column);
    let [header, body] =
        Layout::vertical([Constraint::Length(COLUMN_HEADER_HEIGHT), Constraint::Min(0)])
            .areas(area);
    let visible = (body.height / CARD_HEIGHT) as usize;
    let selected_row = members.iter().position(|m| *m == app.selected);
    let start = board::scroll_start(selected_row.unwrap_or(0), visible, members.len());
    let above = start;
    let below = members.len().saturating_sub(start + visible);
    let mut title = vec![
        Span::styled("● ", Style::new().fg(color)),
        Span::styled(
            column.title(),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {}", members.len()),
            Style::new().fg(palette::DIM),
        ),
    ];
    let unseen = members
        .iter()
        .filter(|m| app.cards[**m].moved_at.is_some())
        .count();
    if unseen > 0 {
        title.push(Span::styled(
            format!("  ✦ {unseen} new"),
            Style::new()
                .fg(palette::ORANGE)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if above > 0 {
        title.push(dim(format!("  ▲{above}")));
    }
    let hidden = app.hidden_in(column);
    if hidden > 0 {
        title.push(Span::styled(
            format!("  {hidden} hidden"),
            Style::new().fg(palette::CYAN),
        ));
    }
    if below > 0 {
        title.push(dim(format!("  ▼{below}")));
    }
    let rule = Line::from(Span::styled(
        "━".repeat(area.width as usize),
        Style::new().fg(if selected_row.is_some() {
            color
        } else {
            palette::FAINT
        }),
    ));
    frame.render_widget(Paragraph::new(vec![Line::from(title), rule]), header);
    if members.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "nothing here",
                Style::new().fg(palette::FAINT),
            )))
            .centered(),
            Rect {
                height: 2.min(body.height),
                ..body
            },
        );
        return;
    }
    for (slot, card_index) in members.iter().skip(start).take(visible).enumerate() {
        let card_area = Rect {
            y: body.y + slot as u16 * CARD_HEIGHT,
            height: CARD_HEIGHT,
            ..body
        };
        draw_card(
            frame,
            app,
            &app.cards[*card_index],
            *card_index == app.selected,
            color,
            card_area,
        );
    }
}

fn draw_card(frame: &mut Frame, app: &App, card: &Card, selected: bool, accent: Color, area: Rect) {
    let background = if selected {
        palette::CARD_SELECTED
    } else {
        palette::CARD
    };
    let border_color = match (selected, card.moved_at.is_some()) {
        (_, true) => palette::ORANGE,
        (true, false) => accent,
        (false, false) => palette::FAINT,
    };
    let mut block = Block::bordered()
        .border_type(if selected {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(Style::new().fg(border_color))
        .style(Style::new().bg(background))
        .padding(Padding::horizontal(1));
    if let Some(moved_at) = &card.moved_at {
        block = block.title_top(
            Line::from(vec![
                pill("NEW", palette::ORANGE),
                Span::styled(
                    format!(" {} ", local_clock(moved_at)),
                    Style::new().fg(palette::ORANGE),
                ),
            ])
            .right_aligned(),
        );
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [title_area, meta_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(1)]).areas(inner);
    let title_style = if selected {
        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(palette::TEXT)
    };
    frame.render_widget(
        Paragraph::new(card.title.clone())
            .style(title_style)
            .wrap(Wrap { trim: true }),
        title_area,
    );
    frame.render_widget(Paragraph::new(card_meta(app, card)), meta_area);
}

fn card_meta(app: &App, card: &Card) -> Line<'static> {
    let (badge, badge_color) = source_badge(&card.source);
    let mut spans = vec![
        Span::styled(
            badge,
            Style::new().fg(badge_color).add_modifier(Modifier::BOLD),
        ),
        dim(format!(" #{}", card.rank)),
    ];
    if Column::of(card.state) == Column::ToDo && card.state != CardState::Inbox {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            card.state.label().to_lowercase(),
            Style::new()
                .fg(state_color(card.state))
                .add_modifier(Modifier::BOLD),
        ));
    }
    if card.autonomy.is_some() && app.card_autonomy(card) != app.board_autonomy(card.board_key()) {
        let own = app.card_autonomy(card);
        spans.push(Span::styled(" ◆", Style::new().fg(autonomy_color(own))));
    }
    if app.is_drafting(&card.id) {
        spans.push(Span::styled(" drafting…", Style::new().fg(palette::CYAN)));
    } else if let Some(step) = &card.step {
        spans.push(dim(format!(" · {step}")));
    }
    Line::from(spans)
}

fn panel(title: &str, accent: Color) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::FAINT))
        .title(Span::styled(
            format!(" {title} "),
            Style::new().fg(accent).add_modifier(Modifier::BOLD),
        ))
        .style(Style::new().bg(palette::PANEL))
        .padding(Padding::horizontal(1))
}

fn draw_detail(frame: &mut Frame, app: &App, area: Rect) {
    let Some(card) = app.selected_card() else {
        return;
    };
    let has_preview = !app.preview.is_empty();
    let [info, preview] = Layout::horizontal([
        Constraint::Fill(3),
        Constraint::Fill(if has_preview { 2 } else { 0 }),
    ])
    .spacing(1)
    .areas(area);
    let accent = state_color(card.state);
    let (badge, badge_color) = source_badge(&card.source);
    let autonomy = app.card_autonomy(card);
    let autonomy_note = if card.autonomy.is_some() {
        " (this card)"
    } else {
        ""
    };
    let mut lines = vec![
        Line::from(Span::styled(
            card.title.clone(),
            Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            pill(card.state.label().to_uppercase(), accent),
            Span::raw(" "),
            pill(badge, badge_color),
            Span::raw(" "),
            pill(card.kind.as_str().to_uppercase(), palette::FAINT),
            Span::raw(" "),
            Span::styled(
                format!("{}{autonomy_note}", autonomy_label(autonomy).to_lowercase()),
                Style::new().fg(autonomy_color(autonomy)),
            ),
        ]),
        Line::default(),
    ];
    let field = |name: &'static str, value: String, color: Color| {
        Line::from(vec![
            Span::styled(format!("{name:<6}"), Style::new().fg(palette::DIM)),
            Span::styled(value, Style::new().fg(color)),
        ])
    };
    if !card.reason.is_empty() {
        lines.push(field("why", card.reason.clone(), palette::TEXT));
    }
    if !card.outside_status.is_empty() {
        lines.push(field("now", card.outside_status.clone(), palette::TEXT));
    }
    if let Some(step) = &card.step {
        lines.push(field("step", step.clone(), palette::TEXT));
    }
    if !card.url.is_empty() {
        lines.push(field("link", card.url.clone(), palette::CYAN));
    }
    if let Some(repo) = &card.repo {
        lines.push(field("repo", repo.clone(), palette::TEXT));
    }
    if let Some(dir) = &card.worktree {
        lines.push(field("dir", dir.clone(), palette::DIM));
    }
    if !app.selected_events.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from(dim("activity")));
        for event in &app.selected_events {
            lines.push(Line::from(vec![
                dim(format!("{} ", local_clock(&event.at))),
                Span::styled(
                    format!("{:<8} ", event.kind),
                    Style::new().fg(palette::BLUE),
                ),
                Span::styled(
                    one_line(&event.text, ACTIVITY_WIDTH),
                    Style::new().fg(palette::TEXT),
                ),
            ]));
        }
    }
    lines.push(Line::default());
    lines.push(Line::from(dim(if card.brief_edited {
        "brief (edited)"
    } else {
        "brief"
    })));
    lines.extend(
        card.brief
            .lines()
            .take(8)
            .map(|l| Line::from(Span::styled(l.to_string(), Style::new().fg(palette::DIM)))),
    );
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .wrap(Wrap { trim: false })
            .block(panel("Details", accent)),
        info,
    );
    if has_preview {
        let rows = preview.height.saturating_sub(2) as usize;
        let tail: Vec<&str> = app.preview.lines().collect();
        let visible = tail[tail.len().saturating_sub(rows)..].join("\n");
        frame.render_widget(
            Paragraph::new(visible)
                .style(Style::new().fg(palette::DIM))
                .block(panel("Worker · Enter opens · w new window", palette::GREEN)),
            preview,
        );
    }
}

fn draw_approvals(frame: &mut Frame, app: &App, area: Rect) {
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
            .spacing(1)
            .areas(area);
    let items: Vec<ListItem> = if app.approvals.is_empty() {
        vec![ListItem::new(dim("Nothing waiting for approval."))]
    } else {
        app.approvals
            .iter()
            .map(|a| {
                ListItem::new(vec![
                    Line::from(Span::styled(
                        app.approval_heading(a),
                        Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        a.tool.rsplit("__").next().unwrap_or(&a.tool).to_string(),
                        Style::new().fg(palette::YELLOW),
                    )),
                    Line::default(),
                ])
            })
            .collect()
    };
    let mut state = ListState::default()
        .with_selected((!app.approvals.is_empty()).then_some(app.approval_selected));
    let list = List::new(items)
        .block(panel("Waiting for your yes", palette::YELLOW))
        .highlight_symbol("▌ ")
        .highlight_style(Style::new().bg(palette::CARD_SELECTED));
    frame.render_stateful_widget(list, left, &mut state);
    let detail = match app.approvals.get(app.approval_selected) {
        Some(a) => Text::from(vec![
            Line::from(Span::styled(
                app.approval_heading(a),
                Style::new().fg(palette::TEXT).add_modifier(Modifier::BOLD),
            )),
            Line::from(vec![
                dim("tool  "),
                Span::styled(a.tool.clone(), Style::new().fg(palette::YELLOW)),
            ]),
            Line::default(),
        ])
        .into_iter()
        .chain(
            a.input
                .lines()
                .map(|l| Line::from(Span::styled(l.to_string(), Style::new().fg(palette::TEXT)))),
        )
        .collect::<Vec<_>>()
        .into(),
        None => Text::default(),
    };
    frame.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: false })
            .block(panel("Exact draft", palette::YELLOW)),
        right,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let sections: [(&str, &[(&str, &str)]); 3] = [
        (
            "Board",
            &[
                ("←↓↑→ hjkl", "move between cards and columns"),
                ("g / G", "top or bottom of the column"),
                (
                    "Enter, s",
                    "start the card's worker, or open it in this window",
                ),
                (
                    "n",
                    "new card from your own idea: write it in $EDITOR, the worker starts",
                ),
                (
                    "N",
                    "same, but the card waits in To do so you can read the prompt first",
                ),
                ("e", "edit the brief before starting"),
                ("T", "cycle autonomy for this card only"),
                ("w", "open the card's worker in a new Ghostty window"),
                ("x", "stop the worker (ends its tmux session)"),
                (
                    "U / X",
                    "after a computer restart: resume the cut-off workers, or keep them stopped",
                ),
                ("d", "close the card as done"),
                ("o", "open the source link"),
                ("r", "refresh this board: collect and rank your work now"),
                ("R", "refresh every board, one after another"),
                (
                    "t",
                    "cycle this board's autonomy: ask first, autopilot, autonomous",
                ),
                ("[ / ]", "previous or next board"),
                ("1-9", "jump to that board"),
                ("B", "board picker"),
                (
                    "/",
                    "filter this board: words, src:, repo:, kind:, state:, -word to leave out. Esc clears",
                ),
                ("a", "approvals panel"),
                ("A", "switch to the next Claude account (needs claude-swap)"),
                (
                    ", or S",
                    "settings: autonomy, models, projects, boards, sources, accounts, apps",
                ),
                ("q", "quit (workers keep running)"),
            ],
        ),
        (
            "Approvals",
            &[
                ("y", "approve and send as drafted"),
                ("n", "deny, with a note the worker reads"),
                (
                    "E",
                    "edit the draft in $EDITOR, then approve the edited version",
                ),
                ("Enter", "open that worker in this window"),
                (
                    "popup",
                    "opens when an approval arrives: y n e o, or ↑↓ and Enter; Esc for later",
                ),
            ],
        ),
        (
            "Workers",
            &[
                (
                    "NEW",
                    "orange card: it moved to Running, Needs you or Review since you last looked; move onto it to clear",
                ),
                (
                    "prefix b",
                    "in a worker, tmux prefix then b brings you back to the board",
                ),
                (
                    "autopilot",
                    "only Slack sends and scheduled Slack messages wait for you",
                ),
            ],
        ),
    ];
    let mut lines = Vec::new();
    for (title, keys) in sections {
        lines.push(Line::from(Span::styled(
            title,
            Style::new().fg(palette::BLUE).add_modifier(Modifier::BOLD),
        )));
        for (key, text) in keys {
            lines.push(Line::from(vec![
                Span::styled(format!("  {key:<12}"), Style::new().fg(palette::YELLOW)),
                Span::styled(*text, Style::new().fg(palette::TEXT)),
            ]));
        }
        lines.push(Line::default());
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel("Keys", palette::BLUE)),
        area,
    );
}

fn key_hints(hints: &[(&str, &str)]) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    for (key, label) in hints {
        spans.push(Span::styled(
            format!(" {key} "),
            Style::new().fg(palette::TEXT).bg(palette::FAINT),
        ));
        spans.push(dim(format!(" {label}   ")));
    }
    Line::from(spans)
}

fn filter_note(app: &App) -> Option<Line<'static>> {
    if !app.is_filtered() {
        return None;
    }
    let mut spans = vec![pill("filtered", palette::CYAN)];
    let saved = app.active().filter.trim().to_string();
    if !saved.is_empty() {
        spans.push(dim(format!(" saved: {saved}")));
    }
    if !app.quick_filter.trim().is_empty() {
        spans.push(Span::styled(
            format!("  / {}", app.quick_filter.trim()),
            Style::new().fg(palette::TEXT),
        ));
        spans.push(dim("  Esc clears · / edits"));
    } else {
        spans.push(dim("  / to add a quick filter"));
    }
    Some(Line::from(spans))
}

fn footer_lines(app: &App, mode: &Mode, settings: &SettingsScreen) -> Paragraph<'static> {
    let first = match mode {
        Mode::DenyNote { buffer, .. } => Line::from(vec![
            pill("Note for the worker", palette::YELLOW),
            Span::styled(format!(" {buffer}▏"), Style::new().fg(palette::TEXT)),
            dim("  Enter to deny · Esc to cancel"),
        ]),
        Mode::Filter { buffer } => Line::from(vec![
            pill("/ filter", palette::CYAN),
            Span::styled(format!(" {buffer}▏"), Style::new().fg(palette::TEXT)),
            dim(format!(
                "  {} shown · words, src: repo: kind: state:, -word leaves out · Enter keep · Esc clear",
                app.visible.len()
            )),
        ]),
        Mode::BoardPicker { .. } => key_hints(&[
            ("j/k", "move"),
            ("1-9", "jump"),
            ("Enter", "open board"),
            ("Esc", "close"),
        ]),
        Mode::Normal => match app.view {
            View::Settings if settings.is_typing() => {
                key_hints(&[("Enter", "save"), ("Esc", "cancel")])
            }
            View::Settings if settings.in_sources() => key_hints(&[
                ("↑↓", "move"),
                ("Enter", "open"),
                ("space", "on/off"),
                ("t", "test"),
                ("Tab", "next section"),
                ("Esc", "back"),
            ]),
            View::Settings if settings.in_phone() => key_hints(&[
                ("↑↓", "move"),
                ("←→", "change"),
                ("Enter", "edit"),
                ("t", "test notification"),
                ("Tab", "next section"),
                ("Esc", "back"),
            ]),
            View::Settings => key_hints(&[
                ("↑↓", "move"),
                ("←→", "change"),
                ("Enter", "edit"),
                ("Tab", "next section"),
                ("1-8", "jump"),
                ("Esc", "back"),
            ]),
            View::Approvals => key_hints(&[
                ("y", "approve"),
                ("n", "deny with note"),
                ("E", "edit then approve"),
                ("Enter", "jump"),
                ("a", "back"),
                ("?", "keys"),
            ]),
            _ => key_hints(&[
                ("←→↑↓", "move"),
                ("Enter", "start/open"),
                ("n", "new"),
                ("e", "brief"),
                ("w", "window"),
                ("x", "stop"),
                ("d", "done"),
                ("T/t", "autonomy"),
                ("a", "approvals"),
                (",", "settings"),
                ("r", "refresh"),
                ("/", "filter"),
                ("?", "keys"),
                ("q", "quit"),
            ]),
        },
    };
    let first = match filter_note(app) {
        Some(note) if matches!(mode, Mode::Normal) && app.view == View::Board => note,
        _ => first,
    };
    let second = match (app.banner(), &app.refresh.last_error) {
        (Some(text), _) => Line::from(Span::styled(
            format!(" {text}"),
            Style::new().fg(palette::YELLOW),
        )),
        (None, Some(err)) => Line::from(Span::styled(
            format!(" last refresh failed: {err}"),
            Style::new().fg(palette::RED),
        )),
        (None, None) if app.interrupted > 0 && app.view == View::Board => Line::from(Span::styled(
            format!(" {}", crate::app::interrupted_hint(app.interrupted)),
            Style::new().fg(palette::YELLOW),
        )),
        _ => Line::default(),
    };
    Paragraph::new(vec![first, second])
}

fn one_line(text: &str, width: usize) -> String {
    let first = text.lines().next().unwrap_or_default().trim();
    if first.chars().count() <= width && !text.trim().contains('\n') {
        return first.to_string();
    }
    let cut: String = first.chars().take(width).collect();
    format!("{}…", cut.trim_end())
}

fn local_clock(stamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(stamp)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::app;
    use crate::boards::MAIN_BOARD;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn the_top_bar_shows_the_active_account_and_its_usage() {
        let mut app = app();
        assert!(account_spans(&app).is_empty());
        app.assume_accounts("/opt/cswap", crate::accounts::tests::sample());
        let shown = text(&account_spans(&app));
        assert!(shown.contains("◉ me@alpha.com"), "{shown}");
        assert!(shown.contains("5h 34%"), "{shown}");
        assert!(shown.contains("7d 12%"), "{shown}");
        app.set_active_account("me@beta.com", None).unwrap();
        let stale = text(&account_spans(&app));
        assert!(stale.contains("7d 32% (2d old) · sign in again"), "{stale}");
    }

    #[test]
    fn usage_turns_yellow_then_red_near_the_switch_level() {
        assert_eq!(usage_color(10.0, 95), palette::GREEN);
        assert_eq!(usage_color(70.0, 95), palette::YELLOW);
        assert_eq!(usage_color(95.0, 95), palette::RED);
    }

    fn board_screen(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(150, 14)).unwrap();
        terminal
            .draw(|frame| draw_board(frame, app, frame.area()))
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

    #[test]
    fn a_card_that_moved_unseen_shows_new_on_the_card_and_its_column() {
        let mut app = app();
        app.store.set_state("c", CardState::Review).unwrap();
        app.reload().unwrap();
        let shown = board_screen(&app);
        println!("{shown}");
        assert!(shown.contains("✦ 1 new"));
        assert!(shown.contains(" NEW "));
        app.store.mark_seen("c").unwrap();
        app.reload().unwrap();
        let seen = board_screen(&app);
        assert!(!seen.contains("✦ 1 new"));
        assert!(!seen.contains(" NEW "));
    }

    fn two_boards(app: &mut App) {
        let mut cfg = app.cfg.clone();
        cfg.boards.insert(
            "work".into(),
            crate::boards::BoardConfig {
                name: Some("Work".into()),
                ..Default::default()
            },
        );
        app.apply_config(cfg);
        app.reload().unwrap();
    }

    fn whole_screen(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(150, 20)).unwrap();
        let (mode, popup, settings) = (
            Mode::Normal,
            ApprovalPopup::default(),
            SettingsScreen::default(),
        );
        terminal
            .draw(|frame| draw(frame, app, &mode, &popup, &settings))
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

    fn press_key(app: &mut App, mode: &mut Mode, code: KeyCode) {
        let (mut popup, mut settings) = (ApprovalPopup::default(), SettingsScreen::default());
        handle_key(
            app,
            mode,
            &mut popup,
            &mut settings,
            KeyEvent::new(code, KeyModifiers::NONE),
        )
        .unwrap();
    }

    #[test]
    fn the_header_shows_the_lotus_logo_as_one_wide_symbol() {
        let shown = whole_screen(&app());
        assert!(shown.contains("🪷"));
        assert!(shown.contains("Pushpak"));
        assert_eq!(Span::raw("🪷").width(), 2);
    }

    #[test]
    fn the_board_strip_shows_only_with_more_than_one_board() {
        let mut app = app();
        assert!(!whole_screen(&app).contains("[ ] switch"));
        two_boards(&mut app);
        let shown = whole_screen(&app);
        assert!(shown.contains("[ ] switch"));
        assert!(shown.contains("2 Work"));
        assert!(shown.contains("Pushpak · Main"));
    }

    #[test]
    fn brackets_switch_boards_and_bring_back_the_selection() {
        let mut app = app();
        two_boards(&mut app);
        let mut mode = Mode::Normal;
        assert_eq!(app.selected_card().map(|c| c.id.as_str()), Some("c"));
        press_key(&mut app, &mut mode, KeyCode::Char(']'));
        assert_eq!(app.active_board, "work");
        assert!(app.selected_card().is_none());
        assert!(whole_screen(&app).contains("No cards on Work yet"));
        press_key(&mut app, &mut mode, KeyCode::Char('s'));
        assert_eq!(state_of(&app, "c"), CardState::Inbox);
        press_key(&mut app, &mut mode, KeyCode::Char('['));
        assert_eq!(app.active_board, MAIN_BOARD);
        assert_eq!(app.selected_card().map(|c| c.id.as_str()), Some("c"));
    }

    #[test]
    fn the_picker_jumps_to_a_board() {
        let mut app = app();
        two_boards(&mut app);
        let mut mode = Mode::Normal;
        press_key(&mut app, &mut mode, KeyCode::Char('B'));
        assert!(matches!(mode, Mode::BoardPicker { at: 0 }));
        press_key(&mut app, &mut mode, KeyCode::Char('j'));
        press_key(&mut app, &mut mode, KeyCode::Enter);
        assert!(matches!(mode, Mode::Normal));
        assert_eq!(app.active_board, "work");
        press_key(&mut app, &mut mode, KeyCode::Char('1'));
        assert_eq!(app.active_board, MAIN_BOARD);
    }

    fn state_of(app: &App, id: &str) -> CardState {
        app.store.card(id).unwrap().unwrap().state
    }

    fn add_inbox_card(app: &mut App, id: &str, source: &str, title: &str) {
        let mut card = app.store.card("c").unwrap().unwrap();
        card.id = id.into();
        card.source = source.into();
        card.title = title.into();
        card.rank = 2;
        app.store.insert_card(&card).unwrap();
        app.reload().unwrap();
    }

    fn type_filter(app: &mut App, mode: &mut Mode, text: &str) {
        press_key(app, mode, KeyCode::Char('/'));
        for c in text.chars() {
            press_key(app, mode, KeyCode::Char(c));
        }
    }

    #[test]
    fn the_quick_filter_narrows_the_board_as_you_type_and_esc_clears_it() {
        let mut app = app();
        add_inbox_card(&mut app, "m", "gmail", "Renew the domain");
        let mut mode = Mode::Normal;
        type_filter(&mut app, &mut mode, "src:gmail");
        assert_eq!(app.visible.len(), 1);
        assert_eq!(app.selected_card().map(|c| c.id.as_str()), Some("m"));
        assert!(whole_screen(&app).contains("1 hidden"));
        press_key(&mut app, &mut mode, KeyCode::Enter);
        assert!(matches!(mode, Mode::Normal));
        assert_eq!(app.visible.len(), 1);
        assert!(whole_screen(&app).contains("filtered"));
        press_key(&mut app, &mut mode, KeyCode::Esc);
        assert_eq!(app.visible.len(), 2);
        assert_eq!(app.view, View::Board);
    }

    #[test]
    fn esc_keeps_the_saved_filter() {
        let mut app = app();
        add_inbox_card(&mut app, "m", "gmail", "Renew the domain");
        let mut cfg = app.cfg.clone();
        cfg.boards.insert(
            MAIN_BOARD.into(),
            crate::boards::BoardConfig {
                filter: Some("-src:gmail".into()),
                ..Default::default()
            },
        );
        app.apply_config(cfg);
        app.reload().unwrap();
        assert_eq!(app.visible.len(), 1);
        let mut mode = Mode::Normal;
        type_filter(&mut app, &mut mode, "nothing-matches");
        assert!(app.visible.is_empty());
        assert!(app.selected_card().is_none());
        press_key(&mut app, &mut mode, KeyCode::Esc);
        assert_eq!(app.visible.len(), 1);
        assert_eq!(app.selected_card().map(|c| c.id.as_str()), Some("c"));
    }

    #[test]
    fn moving_skips_hidden_cards_and_badges_count_everything() {
        let mut app = app();
        add_inbox_card(&mut app, "m", "gmail", "Renew the domain");
        add_inbox_card(&mut app, "g", "github", "Fix the build");
        let mut mode = Mode::Normal;
        type_filter(&mut app, &mut mode, "-src:gmail");
        press_key(&mut app, &mut mode, KeyCode::Enter);
        let mut seen = Vec::new();
        for _ in 0..3 {
            seen.push(app.selected_card().unwrap().id.clone());
            press_key(&mut app, &mut mode, KeyCode::Char('j'));
        }
        assert!(!seen.contains(&"m".to_string()));
        assert_eq!(app.board_counts(MAIN_BOARD).cards, 3);
    }
}
